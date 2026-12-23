// The server's solver on the page (web/www/remote.js) in Node: which failures it tries again
// and how long it waits. The page against a real `vibe-rations serve` is web/e2e/server.test.mjs.

import assert from "node:assert/strict";
import { test } from "node:test";
import { RemoteSolver, backoff, transient, underlayOf } from "../www/remote.js";
import { files } from "../www/files.js";
// What later changes added, looked up when a test runs, so a page without them fails those
// tests alone.
import * as remote from "../www/remote.js";

test("a lost connection is worth trying again; the server's own answers are not", () => {
  // fetch's failure for want of a connection, and a tunnel's or proxy's gateway errors.
  assert.ok(transient(new TypeError("Failed to fetch")));
  // A request nobody answered within its patience (remote.js's `call`).
  assert.ok(transient(new DOMException("no answer from the server within 20 s", "TimeoutError")));
  for (const status of [502, 503, 504]) assert.ok(transient(Object.assign(new Error("gateway"), { status })));
  // The server answered: no such run, a conflict, a failure of its own.
  for (const status of [404, 409, 500]) assert.ok(!transient(Object.assign(new Error("answered"), { status })));
  assert.ok(!transient(new Error("no status")));
  assert.ok(!transient(undefined));
});

test("tries again after 0.5, 1, 2, 4 and 8 s, then every 10 s", () => {
  assert.deepEqual([1, 2, 3, 4, 5, 6, 7, 20].map(backoff), [500, 1000, 2000, 4000, 8000, 10_000, 10_000, 10_000]);
});

test("following a run says it is reconnecting, backs off, and goes on once answered", async () => {
  // No server here: the solver's first request fails at once, which it reports as it starts.
  const solver = new RemoteSolver();
  const sent = [];
  solver.onmessage = ({ data }) => sent.push(data);
  const results = [new TypeError("Failed to fetch"), new TypeError("Failed to fetch"), true, false];
  let calls = 0;
  const started = Date.now();
  await solver.follow(
    () => true,
    async () => {
      const r = results[calls++];
      if (r instanceof Error) throw r;
      return r;
    },
    () => 0,
  );
  assert.equal(calls, 4, "it stopped when the report said the run had ended");
  assert.deepEqual(
    sent.filter((m) => m.type === "reconnecting").map((m) => [m.attempt, m.message]),
    [
      [1, "Failed to fetch"],
      [2, "Failed to fetch"],
    ],
  );
  assert.ok(Date.now() - started >= backoff(1) + backoff(2) - 50, "it didn't back off");
  // Any other error ends it, for the caller to report.
  await assert.rejects(
    solver.follow(
      () => true,
      async () => {
        throw Object.assign(new Error("no run"), { status: 404 });
      },
      () => 0,
    ),
    /no run/,
  );
  solver.terminate();
});

test("the page asks a run server, and only a run server, of itself", async () => {
  // Each answer `mode.json` may get, from a static host, a run server or neither.
  const hosts = {
    static: () => new Response('{"server": false}\n'),
    server: () => new Response('{"server":true}\n'),
    missing: () => new Response("404\n", { status: 404 }),
    unreachable: () => {
      throw new TypeError("Failed to fetch");
    },
    "not JSON": () => new Response("<!doctype html><title>Not here</title>"),
    "JSON, not an object": () => new Response("null"),
    "a server, said as a string": () => new Response('{"server": "true"}'),
    "an error": () => new Response('{"server": true}', { status: 500 }),
  };
  for (const [host, mode] of Object.entries(hosts)) {
    const asked = [];
    const get = async (url, options = {}) => {
      asked.push([url, options.cache]);
      return url === "mode.json" ? mode() : new Response(JSON.stringify({ threads: 4 }));
    };
    const found = await remote.findServer(get);
    if (host === "server") {
      assert.deepEqual(found, { threads: 4 });
      assert.deepEqual(asked, [["mode.json", "no-cache"], ["/api/info", undefined]]);
    } else {
      // Asked nothing under /api/, which a static host answers 404.
      assert.equal(found, null, host);
      assert.deepEqual(asked, [["mode.json", "no-cache"]], host);
    }
  }
  // A run server that doesn't answer what it is: none to plan for, and no error.
  const down = async (url) => (url === "mode.json" ? new Response('{"server": true}') : new Response("", { status: 502 }));
  assert.equal(await remote.findServer(down), null);
});

/// A fake `vibe-rations serve` behind fetch, with one run, "r1": its status answers at once,
/// the pictures whenever `hold` lets them (`release()`), `down` makes requests fail as a
/// lost connection does, `silent` leaves them unanswered for good (a tunnel that died, its
/// connection still open), and `slow` sends a section's body that many milliseconds after
/// its headers. A request is given up when its signal says so, as fetch's is. `close()` stops
/// the solvers that follow it and restores fetch and createImageBitmap.
function fakeServer() {
  const run = { id: "r1", phase: "paused", step: 9, total_steps: 534, time: 0, speed: 0, live: true, started: true };
  // `peak`: the largest velocity the pictures say the run has (X-Peak), none from an older server.
  const fake = { run, log: [], urls: [], held: [], hold: false, down: null, silent: null, slow: 0, solvers: [], peak: "0.25" };
  const answer = (body, status = 200) =>
    new Response(typeof body === "string" ? body : JSON.stringify(body), { status, headers: { "X-Clip": "1" } });
  // A section's values, or the model under it, as the server sends them: raw 32-bit floats.
  const floats = (n, headers) => new Response(new Float32Array(n).buffer, { headers });
  const saved = { fetch: globalThis.fetch, createImageBitmap: globalThis.createImageBitmap };
  globalThis.createImageBitmap = async () => ({ width: 1, height: 1, close() {} });
  globalThis.fetch = async (path, { method = "GET", signal } = {}) => {
    const url = new URL(path, "http://server/");
    fake.log.push(`${method} ${url.pathname}`);
    fake.urls.push(url);
    if (fake.down?.(method, url.pathname)) throw new TypeError("Failed to fetch");
    if (fake.silent?.(method, url.pathname)) {
      await new Promise((_, reject) => signal?.addEventListener("abort", () => reject(signal.reason)));
    }
    if (url.pathname === "/api/info") return answer({ threads: 4 });
    if (url.pathname === "/api/runs/r1") return answer({ ...run });
    // As the server does: a run already as asked answers its status; one ended, a 409.
    if (method === "POST" && url.pathname === "/api/runs/r1/resume") {
      if (run.phase !== "paused" && run.phase !== "running") return answer({ error: `the run is ${run.phase}, not paused` }, 409);
      run.phase = "running";
      run.started = true;
      return answer({ ...run });
    }
    if (method === "POST" && url.pathname === "/api/runs/r1/pause") {
      if (run.phase !== "running" && run.phase !== "paused") return answer({ error: `the run is ${run.phase}, not running` }, 409);
      run.phase = "paused";
      return answer({ ...run });
    }
    if (url.pathname.startsWith("/api/runs/r1/section")) {
      if (fake.hold) await new Promise((resolve) => fake.held.push(resolve));
      // The connection may have gone while the picture was held.
      if (fake.down?.(method, url.pathname)) throw new TypeError("Failed to fetch");
      // Each plane its own clip, as the solver's are.
      const clip = { yz: "2", xy: "0.5" }[url.searchParams.get("plane")] ?? "1";
      const headers = { "X-Width": "2", "X-Height": "2", "X-Clip": clip, ...(fake.peak ? { "X-Peak": fake.peak } : {}) };
      if (!fake.slow) return floats(4, headers);
      // Its body after `slow` ms, as through a slow line, unless the request is given up.
      const body = new ReadableStream({
        start(controller) {
          const timer = setTimeout(() => {
            controller.enqueue(new Uint8Array(16));
            controller.close();
          }, fake.slow);
          signal?.addEventListener("abort", () => {
            clearTimeout(timer);
            controller.error(signal.reason);
          });
        },
      });
      return new Response(body, { headers });
    }
    if (url.pathname.startsWith("/api/runs/r1/underlay")) return floats(8, { "X-Width": "2", "X-Height": "2" });
    if (url.pathname.startsWith("/api/runs/r1/volume")) {
      const headers = { "X-Width": "3", "X-Height": "2", "X-Depth": "2", "X-Stride": "4", "X-Max": "5", "X-Clip": "3", ...(fake.peak ? { "X-Peak": fake.peak } : {}) };
      return new Response(new Uint8Array(12).fill(9).buffer, { headers });
    }
    return answer({ error: "no such thing" }, 404);
  };
  fake.release = () => fake.held.splice(0).forEach((resolve) => resolve());
  fake.close = () => {
    for (const solver of fake.solvers) solver.terminate();
    fake.release();
    Object.assign(globalThis, saved);
  };
  return fake;
}

/// Waits until `ready()`, or fails after `ms`.
async function until(ready, ms = 5000) {
  const end = Date.now() + ms;
  while (!ready()) {
    if (Date.now() > end) throw new Error("timed out");
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

/// A server's solver following run r1, and what it sends the page.
function following(fake) {
  const solver = new RemoteSolver();
  const sent = [];
  solver.onmessage = ({ data }) => sent.push(data);
  solver.id = fake.run.id;
  fake.solvers.push(solver);
  const states = () => sent.filter((m) => m.type === "state");
  return { solver, sent, states };
}

test("a status read before a run was resumed doesn't end following it, or say it's paused", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent, states } = following(fake);
    // The poll reads "paused" and is fetching its picture when the page asks to run.
    fake.hold = true;
    solver.poll();
    await until(() => fake.held.length === 1);
    solver.postMessage({ type: "run", id: 5 });
    await until(() => states().some((m) => m.id === 5));
    assert.deepEqual(states().at(-1), { type: "state", running: true, id: 5 });
    fake.hold = false;
    fake.release();
    // The paused status is out of date: no frame or state of it, and following goes on.
    await until(() => sent.filter((m) => m.type === "frame").length >= 1);
    assert.deepEqual(
      sent.filter((m) => m.type === "state" || m.type === "frame").map((m) => (m.type === "state" ? `state ${m.running}` : "frame")),
      ["state true", "frame", "state true"],
    );
    assert.ok(solver.polling, "it stopped following the run");
    // And it follows the run to its end.
    fake.run.phase = "done";
    await until(() => !solver.polling);
    assert.deepEqual(states().at(-1), { type: "state", running: false, done: true });
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a poll asked for while one is ending follows the run once more", async () => {
  const fake = fakeServer();
  try {
    const { solver, states } = following(fake);
    fake.hold = true;
    solver.poll();
    await until(() => fake.held.length === 1);
    // The run is resumed elsewhere; the loop ending on its paused status is asked to poll.
    fake.run.phase = "running";
    solver.poll();
    fake.hold = false;
    fake.release();
    await until(() => states().some((m) => m.running));
    assert.ok(solver.polling);
    fake.run.phase = "done";
    await until(() => !solver.polling);
  } finally {
    fake.close();
  }
});

test("a pause asked for while the connection is down waits for it, and then pauses", async () => {
  const fake = fakeServer();
  try {
    fake.run.phase = "running";
    const { solver, sent, states } = following(fake);
    let failures = 0;
    fake.down = (method, path) => method === "POST" && path.endsWith("/pause") && failures++ < 2;
    solver.postMessage({ type: "pause", id: 3 });
    await until(() => states().some((m) => m.id === 3), 10_000);
    assert.deepEqual(states().at(-1), { type: "state", running: false, id: 3 });
    assert.equal(fake.run.phase, "paused", "the server never heard the pause");
    assert.deepEqual(
      sent.filter((m) => m.type === "reconnecting").map((m) => m.attempt),
      [1, 2],
    );
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a request nobody answers is given up after its patience, and following goes on once the server answers", async () => {
  const fake = fakeServer();
  try {
    fake.run.phase = "running";
    const { solver, sent } = following(fake);
    solver.patience = 200;
    // The first picture's request goes into a connection that died: nothing ever answers it.
    let unanswered = 0;
    fake.silent = (method, path) => path.endsWith("/section") && unanswered++ < 1;
    solver.poll();
    await until(() => sent.some((m) => m.type === "frame"));
    assert.deepEqual(
      sent.filter((m) => m.type === "reconnecting").map((m) => [m.attempt, m.message]),
      [[1, "no answer from the server within 0.2 s"]],
    );
    assert.ok(solver.polling, "it stopped following the run");
    fake.run.phase = "done";
    await until(() => !solver.polling);
    assert.deepEqual(sent.filter((m) => m.type === "state").at(-1), { type: "state", running: false, done: true });
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a Run nobody answers is sent again after its patience, and runs the run", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent, states } = following(fake);
    solver.patience = 200;
    solver.live = false;
    let unanswered = 0;
    fake.silent = (method, path) => method === "POST" && path.endsWith("/resume") && unanswered++ < 1;
    solver.postMessage({ type: "run", id: 4 });
    await until(() => states().some((m) => m.id === 4));
    assert.deepEqual(states().find((m) => m.id === 4), { type: "state", running: true, id: 4 });
    assert.equal(fake.run.phase, "running", "the server never heard the Run");
    assert.deepEqual(
      sent.filter((m) => m.type === "reconnecting").map((m) => m.attempt),
      [1],
    );
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("an answer whose body takes longer than the patience to come is not given up", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent } = following(fake);
    solver.patience = 100;
    // A picture's values through a slow line: the server answered, its bytes are on their way.
    fake.slow = 300;
    await solver.redraw();
    assert.deepEqual(
      sent.filter((m) => m.type === "frame").map((m) => m.section.values.length),
      [4],
    );
    assert.deepEqual(sent.filter((m) => m.type === "reconnecting" || m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run and Pause asked twice are answered alike, as the server takes them twice, with no error", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent, states } = following(fake);
    solver.live = false;
    // Two quick presses, or one sent again through a dropped connection: both reach the server.
    solver.postMessage({ type: "run", id: 1 });
    solver.postMessage({ type: "run", id: 2 });
    await until(() => states().some((m) => m.id === 2));
    assert.deepEqual(
      states().filter((m) => m.id !== undefined),
      [
        { type: "state", running: true, id: 1 },
        { type: "state", running: true, id: 2 },
      ],
    );
    solver.postMessage({ type: "pause", id: 3 });
    solver.postMessage({ type: "pause", id: 4 });
    await until(() => states().some((m) => m.id === 4));
    assert.deepEqual(
      states().filter((m) => m.id > 2),
      [
        { type: "state", running: false, id: 3 },
        { type: "state", running: false, id: 4 },
      ],
    );
    assert.equal(fake.run.phase, "paused");
    assert.deepEqual(
      fake.log.filter((r) => r.startsWith("POST")),
      ["POST /api/runs/r1/resume", "POST /api/runs/r1/resume", "POST /api/runs/r1/pause", "POST /api/runs/r1/pause"],
    );
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run on a run that has ended (409) says it is done, with no error", async () => {
  const fake = fakeServer();
  try {
    fake.run.phase = "done";
    fake.run.step = fake.run.total_steps;
    const { solver, sent, states } = following(fake);
    solver.live = false;
    solver.postMessage({ type: "run", id: 7 });
    await until(() => states().some((m) => m.id === 7));
    assert.deepEqual(states().at(-1), { type: "state", running: false, done: true, id: 7 });
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
    assert.ok(!solver.polling, "it follows a run that has ended");
  } finally {
    fake.close();
  }
});

test("a run the page set up is no longer its to forget once a status says anyone started it", async () => {
  const fake = fakeServer();
  try {
    const { solver } = following(fake);
    solver.live = false;
    // Set up by this page, paused at step 0, then run from the command line.
    solver.unstarted = true;
    Object.assign(fake.run, { phase: "running", step: 40, started: true });
    solver.poll();
    await until(() => !solver.unstarted);
    fake.run.phase = "done";
    await until(() => !solver.polling);
  } finally {
    fake.close();
  }
});

test("a picture lost with the connection while a poll follows the run is the poll's to draw", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent } = following(fake);
    // A view changed while the run is paused: its picture is on its way when the run is
    // resumed (elsewhere) and followed, and the poll's picture waits for it (frames go one
    // after the other).
    fake.hold = true;
    solver.postMessage({ type: "view", view: { field: "vx" } });
    await until(() => fake.held.length === 1);
    fake.run.phase = "running";
    const statuses = () => fake.log.filter((r) => r === "GET /api/runs/r1").length;
    const read = statuses();
    solver.poll();
    await until(() => statuses() > read);
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.equal(fake.held.length, 1, "the poll's picture didn't wait");
    // The connection goes, with both on their way.
    let lost = true;
    fake.down = () => lost;
    fake.hold = false;
    fake.release();
    await until(() => sent.some((m) => m.type === "reconnecting"));
    lost = false;
    await until(() => sent.some((m) => m.type === "frame"), 10_000);
    fake.run.phase = "done";
    await until(() => !solver.polling, 10_000);
    // The poll said it was reconnecting, and drew once it was back: no error.
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a run replaced while its frame was on its way sends nothing of it", async () => {
  const fake = fakeServer();
  try {
    fake.run.phase = "running";
    const { solver, sent } = following(fake);
    fake.hold = true;
    solver.poll();
    await until(() => fake.held.length === 1);
    // The page sets another configuration up: this run is no longer followed.
    solver.id = "r2";
    fake.hold = false;
    fake.release();
    await until(() => !solver.polling);
    assert.deepEqual(sent.filter((m) => m.type === "frame" || m.type === "state"), []);
    // Nothing asked of the new run in the old one's name.
    assert.deepEqual(fake.log.filter((r) => r.includes("r2")), []);
  } finally {
    fake.close();
  }
});

test("a 3D view's frame has its three slices on one scale, asked for one at a time, and the models the last lacked", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent } = following(fake);
    solver.view = { field: "vz", plane: "xz", index: 2, at: [0, 0, 0], show: "slices", gather: null };
    await solver.frame(fake.run, () => true, "r1");
    solver.view = { ...solver.view, plane: "3d", at: [1, 2, 3] };
    fake.urls.length = 0;
    fake.hold = true;
    const frame = solver.frame(fake.run, () => true, "r1");
    // One section at a time (chosen while a burst of new connections could stall the server;
    // it draws them one at a time anyway, under the run's lock).
    for (let i = 0; i < 3; i++) {
      await until(() => fake.held.length === 1);
      await new Promise((resolve) => setTimeout(resolve, 20));
      assert.equal(fake.held.length, 1, "two sections asked for at once");
      fake.release();
    }
    await frame;
    const f = sent.filter((m) => m.type === "frame").at(-1);
    const asked = (path) => fake.urls.filter((u) => u.pathname.endsWith(path)).map((u) => `${u.searchParams.get("plane")} ${u.searchParams.get("index")}`);
    assert.deepEqual(asked("/section"), ["yz 1", "xz 2", "xy 3"]);
    // The xz slice through y node 2 was the plane in the last frame: its model isn't asked again.
    assert.deepEqual(asked("/underlay"), ["yz 1", "xy 3"]);
    assert.deepEqual(f.underlays.map((u) => u.key), ["yz 1", "xy 3"]);
    assert.equal(f.section, null);
    assert.deepEqual([f.slices.yz.clip, f.slices.xz.clip, f.slices.xy.clip, f.slices.clip, f.clip], [2, 1, 0.5, 2, 2]);
    assert.deepEqual(f.view, { field: "vz", plane: "3d", index: 2, at: [1, 2, 3], show: "slices", gather: null });
    // The view's `at` is the frame's own: the solver's view changing later changes nothing sent.
    solver.view.at[0] = 9;
    assert.deepEqual(f.view.at, [1, 2, 3]);
  } finally {
    fake.hold = false;
    fake.close();
  }
});

test("two frames asked for at once draw one after the other, the model under them asked for once", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent } = following(fake);
    solver.view = { field: "vz", plane: "xz", index: 2, at: [0, 0, 0], gather: null };
    // A run or pause request's status and the poll's, at once, for a run whose model the page
    // hasn't had.
    fake.hold = true;
    const first = solver.frame(fake.run, () => true, "r1");
    const second = solver.frame(fake.run, () => true, "r1");
    for (let i = 0; i < 2; i++) {
      await until(() => fake.held.length === 1);
      await new Promise((resolve) => setTimeout(resolve, 20));
      assert.equal(fake.held.length, 1, "two frames' sections asked for at once");
      fake.release();
    }
    await Promise.all([first, second]);
    assert.equal(fake.log.filter((r) => r.endsWith("/underlay")).length, 1);
    const frames = sent.filter((m) => m.type === "frame");
    assert.equal(frames.length, 2);
    assert.deepEqual(
      frames.map((f) => f.underlays.length),
      [1, 0],
    );
  } finally {
    fake.hold = false;
    fake.close();
  }
});

test("a 3D view's frame from a server has |v| in the volume when it shows it, and no slices when it shows it alone", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent } = following(fake);
    solver.view = { field: "vz", plane: "3d", index: 0, at: [1, 2, 3], show: "both", gather: null };
    await solver.frame(fake.run, () => true, "r1");
    let f = sent.filter((m) => m.type === "frame").at(-1);
    assert.deepEqual([f.volume.width, f.volume.height, f.volume.depth, f.volume.stride, f.volume.max, f.volume.clip], [3, 2, 2, 4, 5, 3]);
    assert.deepEqual([...f.volume.values], Array(12).fill(9));
    assert.ok(f.slices);
    assert.equal(f.clip, 2, "the slices' scale");
    // At most half a MiB a frame, through whatever tunnel.
    const asked = fake.urls.filter((u) => u.pathname.endsWith("/volume"));
    assert.deepEqual(
      asked.map((u) => u.searchParams.get("blocks")),
      [String(1 << 19)],
    );
    fake.urls.length = 0;
    solver.view = { ...solver.view, show: "volume" };
    await solver.frame(fake.run, () => true, "r1");
    f = sent.filter((m) => m.type === "frame").at(-1);
    assert.deepEqual(
      fake.urls.map((u) => u.pathname.split("/").at(-1)),
      ["volume"],
    );
    assert.equal(f.slices, null);
    assert.equal(f.clip, 3);
    assert.equal(f.view.show, "volume");
  } finally {
    fake.close();
  }
});

/// A fake `vibe-rations serve` behind fetch that keeps runs as the server does: created, given
/// the model files they need, set up (paused, or running) or refused, resumed and paused (twice
/// alike), forgotten only if never started, and deleted. `requests` has each request's method,
/// path and fetch options; `solver()` makes a server's solver with a planner and collects what
/// it sends; `close()` stops them and restores fetch.
function runsServer() {
  const runs = new Map();
  const keys = new Map();
  let made = 0;
  // `hold`, while set, keeps pictures waiting on the server; `missed`, those that then found
  // their run gone. `holdRuns`, while set, keeps Run (resume) requests on their way, before
  // they reach the server; `holdStatus`, a run's status on its way back, answered as it was.
  // `holdCreate`, `holdPut` and `holdStart` keep a new run, a model file and a start on their
  // way, before they reach the server, unless the page gives the request up (its signal);
  // `refuse` ({status, error}), while set, answers a start;
  // `loseCreate`, while set, loses the answer to a request that makes a run, the run made; a
  // request that carries the `key` of one it made is answered that run, as the server does.
  // `loseStart`, while set, loses a start's answer, the run started; `silentStart` leaves it
  // unanswered for good, the run started, until the request is given up (its signal), as
  // through a tunnel that died. A run of `files.toml` needs `needs`; each run counts `steps`.
  // `down(method, path)`: whether a request fails as a lost connection does.
  const fake = {
    ...{ runs, requests: [], solvers: [], hold: null, missed: [], holdRuns: null, holdStatus: null },
    ...{ holdCreate: null, holdPut: null, holdStart: null, refuse: null, loseCreate: false, loseStart: false, silentStart: false },
    ...{ needs: ["vp.npy", "vs.npy", "rho.npy"], steps: 100, down: null },
  };
  const saved = globalThis.fetch;
  const answer = (body, status = 200) => new Response(JSON.stringify(body), { status });
  // A request held on its way, which its signal can abort, as fetch is then.
  const onItsWay = (hold, signal) =>
    hold &&
    new Promise((resolve, reject) => {
      if (signal?.aborted) return reject(signal.reason);
      signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
      hold.then(resolve);
    });
  globalThis.fetch = async (path, options = {}) => {
    const method = options.method ?? "GET";
    const url = new URL(path, "http://server/");
    fake.requests.push({ method, path: url.pathname, query: url.search, options });
    if (fake.down?.(method, url.pathname)) throw new TypeError("Failed to fetch");
    if (url.pathname === "/api/info") return answer({ threads: 4, machine: { kernels: "avx2" } });
    if (url.pathname === "/api/runs") {
      if (method === "GET") return answer([...runs.values()]);
      await onItsWay(fake.holdCreate, options.signal);
      const key = url.searchParams.get("key");
      if (key && runs.has(keys.get(key))) return answer({ ...runs.get(keys.get(key)) });
      const id = `run${++made}`;
      const name = url.searchParams.get("name");
      const needs = name === "files.toml" ? [...fake.needs] : [];
      runs.set(id, { id, name, kind: "forward", phase: "created", step: 0, total_steps: fake.steps, time: 0, speed: 0, needs, info: null, live: false, started: false });
      if (key) keys.set(key, id);
      if (fake.loseCreate) {
        fake.loseCreate = false;
        throw new TypeError("Failed to fetch");
      }
      return answer(runs.get(id));
    }
    if (method === "POST" && url.pathname.endsWith("/resume")) await fake.holdRuns;
    if (method === "PUT") await onItsWay(fake.holdPut, options.signal);
    if (method === "POST" && url.pathname.endsWith("/start")) await onItsWay(fake.holdStart, options.signal);
    const [, , , id, ...rest] = url.pathname.split("/");
    const r = runs.get(decodeURIComponent(id));
    if (!r) return answer({ error: "no such run" }, 404);
    const action = rest.join("/");
    if (method === "GET" && action === "") {
      const status = { ...r };
      await fake.holdStatus;
      return answer(status);
    }
    if (method === "PUT" && action.startsWith("files/")) {
      r.needs = r.needs.filter((n) => n !== decodeURIComponent(action.slice("files/".length)));
      return answer({ ...r });
    }
    if (method === "POST" && action === "start") {
      if (r.phase !== "created") return answer({ error: `the run has been started already (${r.phase})` }, 409);
      if (r.needs.length) return answer({ error: `upload ${r.needs.join(", ")} first` }, 409);
      if (fake.refuse) return answer({ error: fake.refuse.error }, fake.refuse.status);
      const paused = url.searchParams.get("paused") === "true";
      Object.assign(r, { phase: paused ? "paused" : "running", live: true, info: { steps: r.total_steps, of: r.id }, started: r.started || !paused });
      if (fake.loseStart) {
        fake.loseStart = false;
        throw new TypeError("Failed to fetch");
      }
      if (fake.silentStart) {
        fake.silentStart = false;
        const { signal } = options;
        await new Promise((_, reject) => signal?.addEventListener("abort", () => reject(signal.reason)));
      }
      return answer({ ...r });
    }
    if (method === "POST" && (action === "resume" || action === "pause")) {
      const [from, to] = action === "resume" ? ["paused", "running"] : ["running", "paused"];
      if (r.phase !== from && r.phase !== to) return answer({ error: `the run is ${r.phase}, not ${from}` }, 409);
      Object.assign(r, { phase: to, started: r.started || to === "running" });
      return answer({ ...r });
    }
    if (method === "POST" && action === "forget") {
      if (r.started) return answer({ error: `the run has been started, so it is kept (${r.phase}); DELETE deletes it` }, 409);
      runs.delete(r.id);
      return answer({ deleted: r.id });
    }
    if (method === "DELETE" && action === "") {
      runs.delete(r.id);
      return answer({ deleted: r.id });
    }
    if (action === "config") return new Response("# its configuration");
    if (action === "files/truth.toml") return new Response("# its truth");
    if (action === "outputs") return answer([{ path: "vz.npy", bytes: 3 }]);
    if (action === "outputs/vz.npy") return new Response(new Uint8Array([1, 2, 3]));
    // What only a wavefield in memory gives: the traces as they are, and pictures.
    if (/^(traces\/|section|underlay|gather|volume|model)/.test(action)) {
      await fake.hold;
      if (!runs.has(r.id)) {
        fake.missed.push(url.pathname);
        return answer({ error: "no such run" }, 404);
      }
      if (!r.live) return answer({ error: "this run's wavefield is no longer in memory; its outputs can still be fetched" }, 409);
      return new Response(new Float32Array(4).buffer, { headers: { "X-Width": "2", "X-Height": "2", "X-Clip": "1" } });
    }
    return answer({ error: "no such API call" }, 404);
  };
  fake.solver = ({ planned = planner() } = {}) => {
    const solver = new RemoteSolver({ planned });
    const sent = [];
    solver.onmessage = ({ data }) => sent.push(data);
    // Progress only: these tests are about runs, not pictures.
    solver.live = false;
    fake.solvers.push(solver);
    return { solver, sent, planned, states: () => sent.filter((m) => m.type === "state") };
  };
  // A server's solver for configurations the page can't plan, set up on the server to show
  // them, as every configuration was before the page planned.
  fake.showing = () => fake.solver({ planned: planner({ fallback: "large" }) });
  fake.asked = (method, path) => fake.requests.filter((r) => r.method === method && r.path === path);
  fake.close = () => {
    for (const solver of fake.solvers) solver.terminate();
    globalThis.fetch = saved;
  };
  return fake;
}

/// A planner as config.js's `planned` is to remote.js (app.js gives it the model files): each
/// configuration it plans has an info (its `points`, `steps`, `pml_width` where given, 9
/// receivers of 20 samples, no kernels), the model under a plane (four arrays of its nodes,
/// every value its index; none over 4096 × 4096 nodes) and its traces as three bytes; `made` holds them in turn, each with
/// how often it was freed (`freed`) and the planes asked for (`asked`), and `abandoned` what
/// each was told would say it is given up (config.js's survey asks it). One whose text says
/// "unphysical" is refused; with `fallback` ("large" or "spheres") every one is, as only the
/// server can show it.
function planner({ points = [4, 1, 3], steps = 100, fallback = null, pml_width = 0 } = {}) {
  const made = [];
  const plan = async (toml, { abandoned } = {}) => {
    plan.abandoned.push(abandoned);
    if (plan.fallback) throw Object.assign(new Error("too large for the page's WebAssembly (out of the 4 GiB it can address)"), { fallback: plan.fallback });
    if (/unphysical/.test(toml)) throw new Error("unphysical model at node [0, 0, 0]: vs 3000 m/s ≥ vp 2000 m/s");
    const [nx, ny, nz] = plan.points;
    const size = { xy: [nx, ny], xz: [nx, nz], yz: [ny, nz] };
    const p = {
      toml,
      freed: 0,
      asked: [],
      info: { points: [...plan.points], steps: plan.steps, ...(pml_width ? { pml_width } : {}), receivers: 9, samples: 20 },
      underlay(plane, index) {
        p.asked.push(`${plane} ${index}`);
        const [width, height] = size[plane];
        if (width * height > 2 ** 24) return null;
        return { width, height, values: Float32Array.from({ length: 4 * width * height }, (_, i) => i) };
      },
      tracesNpy: () => new Uint8Array([7, 8, 9]),
      free() {
        p.freed += 1;
      },
    };
    made.push(p);
    return p;
  };
  return Object.assign(plan, { made, points, steps, fallback, abandoned: [] });
}

// The model files a run of files.toml needs, the visitor's.
for (const name of ["vp.npy", "vs.npy", "rho.npy"]) files.open(name, new Uint8Array([1, 2, 3]));

/// Shows `toml`, named `name`, on `solver`, as the page does, and waits until it is: the run's
/// id, null for a configuration planned and not yet a run.
async function setUp(solver, sent, name = "page.toml", toml = "# a configuration") {
  const loads = sent.filter((m) => m.type === "loaded").length;
  solver.postMessage({ type: "load", toml, name });
  await until(() => sent.filter((m) => m.type === "loaded").length > loads || sent.some((m) => m.type === "error"));
  return sent.filter((m) => m.type === "loaded").at(-1)?.id;
}

/// Shows a configuration named `name` and presses Run (request `request`), and waits until Run
/// is answered: the id of the run it made and started.
async function runUp(solver, sent, { request = 1, name = "page.toml" } = {}) {
  await setUp(solver, sent, name);
  solver.postMessage({ type: "run", id: request });
  await until(() => sent.some((m) => m.type === "state" && m.id === request));
  return sent.filter((m) => m.type === "started").at(-1)?.id;
}

/// A promise and what resolves it.
function held() {
  let release;
  const promise = new Promise((resolve) => (release = resolve));
  return [promise, release];
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/// What the page is sent but frames (and the solver's `ready`), in words: "type id running",
/// errors with their words.
const said = (sent) => sent.filter((m) => m.type !== "frame" && m.type !== "ready").map((m) => [m.type, m.id ?? m.during ?? null, m.running ?? m.message ?? null].filter((x) => x !== null).join(" "));

test("before Run the page shows the run planned, its model under the section, asking the server nothing", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.solver();
    solver.live = true;
    assert.equal(await setUp(solver, sent), null);
    const loaded = sent.find((m) => m.type === "loaded");
    // The plan's info, with what only the server says of its set-up: its kernels.
    assert.deepEqual(loaded, { type: "loaded", info: { points: [4, 1, 3], steps: 100, receivers: 9, samples: 20, kernels: "avx2" }, id: null });
    assert.deepEqual(sent.filter((m) => m.type === "state"), [{ type: "state", running: false }]);
    // The view the page asks for once it has the info: the first frame a run set up sends.
    solver.postMessage({ type: "view", view: { field: "vz", plane: "xz", index: 1, gather: "vz" } });
    await until(() => sent.some((m) => m.type === "frame"));
    const f = sent.find((m) => m.type === "frame");
    assert.deepEqual([f.step, f.totalSteps, f.time, f.speed, f.peak, f.clip], [0, 100, 0, 0, 0, 0]);
    assert.deepEqual([f.section.width, f.section.height, f.section.clip, [...f.section.values]], [4, 3, 0, Array(12).fill(0)]);
    assert.deepEqual(
      f.underlays.map((u) => [u.key, u.width, u.height, u.shade[0], u.vp[0], u.vs[0], u.rho[11]]),
      [["xz 1", 4, 3, 0, 12, 24, 47]],
    );
    assert.deepEqual([f.gather.component, f.gather.receivers, f.gather.samples, f.gather.recorded, f.gather.values.length, f.gather.values.some(Boolean)], ["vz", 9, 20, 0, 180, false]);
    // Again: the model under it isn't made twice.
    solver.postMessage({ type: "view", view: { field: "vx" } });
    await until(() => sent.filter((m) => m.type === "frame").length === 2);
    assert.deepEqual(sent.filter((m) => m.type === "frame")[1].underlays, []);
    assert.deepEqual(planned.made[0].asked, ["xz 1"]);
    // Without live pictures, progress alone.
    solver.postMessage({ type: "live", on: false });
    solver.postMessage({ type: "live", on: true });
    await until(() => sent.filter((m) => m.type === "frame").length === 3);
    // Nothing asked of the server but what it is.
    assert.deepEqual(
      fake.requests.map((r) => `${r.method} ${r.path}`),
      ["GET /api/info"],
    );
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a 3D view planned has its three zero slices, the models the last frame lacked, and |v| in a volume that holds nothing", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.solver({ planned: planner({ points: [5, 4, 3] }) });
    solver.live = true;
    await setUp(solver, sent);
    solver.postMessage({ type: "view", view: { field: "vz", plane: "xz", index: 2, gather: null } });
    await until(() => sent.some((m) => m.type === "frame"));
    solver.postMessage({ type: "view", view: { plane: "3d", at: [1, 2, 0], show: "both" } });
    await until(() => sent.filter((m) => m.type === "frame").length === 2);
    const f = sent.filter((m) => m.type === "frame")[1];
    assert.deepEqual(
      ["yz", "xz", "xy"].map((p) => [f.slices[p].width, f.slices[p].height, f.slices[p].clip, f.slices[p].values.some(Boolean)]),
      [
        [4, 3, 0, false],
        [5, 3, 0, false],
        [5, 4, 0, false],
      ],
    );
    assert.equal(f.section, null);
    // The xz slice through y node 2 was the plane in the last frame: its model isn't made again.
    assert.deepEqual(f.underlays.map((u) => u.key), ["yz 1", "xy 0"]);
    assert.deepEqual(planned.made[0].asked, ["xz 2", "yz 1", "xy 0"]);
    assert.deepEqual([f.volume.width, f.volume.height, f.volume.depth, f.volume.stride, f.volume.max, f.volume.clip, [...f.volume.values]], [1, 1, 1, 5, 0, 0, [0]]);
    assert.equal(f.gather, null);
    assert.deepEqual(
      fake.requests.map((r) => `${r.method} ${r.path}`),
      ["GET /api/info"],
    );
  } finally {
    fake.close();
  }
});

test("a plane planned of more than 4096 × 4096 nodes has its zero section and no model under it, which the info list says Run draws", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver({ planned: planner({ points: [4100, 1, 4100] }) });
    solver.live = true;
    await setUp(solver, sent);
    assert.equal(sent.find((m) => m.type === "loaded").note, "The model under the x–z plane, more than 4096 × 4096 nodes, is drawn once Run sets the run up.");
    // With absorbing layers, whose band the key names and the model's shade draws, so is the band.
    const layered = fake.solver({ planned: planner({ points: [4100, 1, 4100], pml_width: 10 }) });
    await setUp(layered.solver, layered.sent);
    assert.equal(
      layered.sent.find((m) => m.type === "loaded").note,
      "The model under the x–z plane, more than 4096 × 4096 nodes, and the absorbing layers' band the key names are drawn once Run sets the run up.",
    );
    solver.postMessage({ type: "view", view: { field: "vz", plane: "xz", index: 0, gather: null } });
    await until(() => sent.some((m) => m.type === "frame"));
    const f = sent.find((m) => m.type === "frame");
    assert.deepEqual([f.section.width, f.section.height, f.underlays], [4100, 4100, []]);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
    // One under the cap has no note.
    const other = fake.solver({ planned: planner({ points: [4096, 1, 4096] }) });
    await setUp(other.solver, other.sent);
    assert.ok(!("note" in other.sent.find((m) => m.type === "loaded")));
  } finally {
    fake.close();
  }
});

test("Traces (.npy) before Run, and while Run makes the run, are the run planned's; after, the server's", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    await setUp(solver, sent, "files.toml");
    solver.postMessage({ type: "npy", component: "vz" });
    await until(() => sent.some((m) => m.type === "npy"));
    assert.deepEqual([...sent.find((m) => m.type === "npy").bytes], [7, 8, 9]);
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    solver.postMessage({ type: "npy", component: "vz" });
    await until(() => sent.filter((m) => m.type === "npy").length === 2);
    assert.deepEqual([...sent.filter((m) => m.type === "npy")[1].bytes], [7, 8, 9]);
    fake.holdPut = null;
    release();
    await until(() => sent.some((m) => m.type === "started"));
    solver.postMessage({ type: "npy", component: "vz" });
    await until(() => sent.filter((m) => m.type === "npy").length === 3);
    assert.equal(sent.filter((m) => m.type === "npy")[2].bytes.length, 16);
    assert.equal(fake.asked("GET", "/api/runs/run1/traces/vz.npy").length, 1);
    // No run asked for before there was one (/api/runs/null/…).
    assert.deepEqual(fake.requests.filter((r) => r.path.includes("null")), []);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run makes the run on the server: named, its model files sent, started not paused; then it is followed with the server's info", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.solver();
    await setUp(solver, sent, "files.toml");
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "state" && m.id === 1));
    assert.deepEqual(
      // The request that makes the run with a key of its own, for a try again to find it by.
      fake.requests.filter((r) => r.method !== "GET").map((r) => `${r.method} ${r.path}${r.query}`.replace(/&key=[0-9a-f]{32}$/, "&key=…")),
      ["POST /api/runs?name=files.toml&key=…", "PUT /api/runs/run1/files/vp.npy", "PUT /api/runs/run1/files/vs.npy", "PUT /api/runs/run1/files/rho.npy", "POST /api/runs/run1/start"],
    );
    assert.equal(fake.asked("POST", "/api/runs").at(0).options.body, "# a configuration");
    assert.deepEqual(said(sent).slice(0, 4), ["loaded", "state false", "started run1", "state 1 true"]);
    assert.deepEqual(sent.find((m) => m.type === "started").info, { steps: 100, of: "run1" });
    assert.equal(solver.id, "run1");
    assert.ok(solver.polling, "it doesn't follow the run");
    // The configuration planned goes once the run is the server's.
    assert.equal(planned.made[0].freed, 1);
    assert.equal(solver.leave(), false, "a run started is the visitor's");
    fake.runs.get("run1").phase = "done";
    await until(() => !solver.polling);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run's step total is the server's from its start, where spheres hide a layer the plan counted", async () => {
  const fake = runsServer();
  try {
    // LOH-like case b of planned.rs: the plan counts 65 steps, the set-up 34.
    fake.steps = 34;
    const { solver, sent } = fake.solver({ planned: planner({ steps: 65 }) });
    solver.live = true;
    await setUp(solver, sent);
    assert.equal(sent.find((m) => m.type === "loaded").info.steps, 65);
    solver.postMessage({ type: "view", view: { field: "vz", plane: "xz", index: 0, gather: null } });
    await until(() => sent.some((m) => m.type === "frame"));
    assert.equal(sent.find((m) => m.type === "frame").totalSteps, 65);
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "frame" && m.totalSteps === 34));
    assert.equal(sent.find((m) => m.type === "started").info.steps, 34);
  } finally {
    fake.close();
  }
});

test("Run's model files, once they take a second, are said one by one, and when they are all there", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "sending"), 3000);
    assert.deepEqual(sent.filter((m) => m.type === "sending"), [{ type: "sending", file: "vp.npy", index: 1, count: 3 }]);
    fake.holdPut = null;
    release();
    await until(() => sent.some((m) => m.type === "started"));
    assert.deepEqual(
      sent.filter((m) => m.type === "sending").map((m) => [m.file, m.index]),
      [
        ["vp.npy", 1],
        ["vs.npy", 2],
        ["rho.npy", 3],
        [null, undefined],
      ],
    );
    // Quick, none is said.
    const quick = fake.solver();
    await runUp(quick.solver, quick.sent, { name: "files.toml" });
    assert.deepEqual(quick.sent.filter((m) => m.type === "sending"), []);
  } finally {
    fake.close();
  }
});

test("Run through a lost connection tries again; a start whose answer was lost is taken from the run's status", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    await setUp(solver, sent);
    let lost = 1;
    fake.down = (method, path) => method === "POST" && path === "/api/runs" && lost-- > 0;
    fake.loseStart = true;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "state" && m.id === 1), 10_000);
    assert.deepEqual(said(sent).slice(2, 6), ["reconnecting Failed to fetch", "reconnecting Failed to fetch", "started run1", "state 1 true"]);
    assert.deepEqual([...fake.runs.keys()], ["run1"]);
    assert.equal(fake.runs.get("run1").phase, "running");
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a start nobody answers is sent again after its patience, and the run it started is followed", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    solver.patience = 100;
    await setUp(solver, sent);
    // The start reaches the server, which starts the run, and no answer ever comes back: a
    // tunnel that died, or a set-up that takes longer than the patience.
    fake.silentStart = true;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "state" && m.id === 1));
    assert.deepEqual(said(sent).slice(2, 5), ["reconnecting no answer from the server within 0.1 s", "started run1", "state 1 true"]);
    // Sent again, the start is refused as started (409), and the run's status answers it.
    assert.deepEqual(
      fake.requests.filter((r) => r.path.startsWith("/api/runs/")).map((r) => `${r.method} ${r.path}`).slice(0, 3),
      ["POST /api/runs/run1/start", "POST /api/runs/run1/start", "GET /api/runs/run1"],
    );
    assert.deepEqual([...fake.runs.keys()], ["run1"]);
    assert.equal(solver.id, "run1");
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a start the server refuses for want of memory (507) is said in its words, forgotten, and Run can be pressed again", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.solver();
    await setUp(solver, sent);
    fake.refuse = { status: 507, error: "the run needs 90 GiB and only 15 GiB is available" };
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "error"));
    assert.deepEqual(said(sent).slice(2), [
      "state 1 false",
      "error start the server hasn't the memory for it now (the run needs 90 GiB and only 15 GiB is available); finished runs it holds can be deleted from the list of runs",
    ]);
    await until(() => !fake.runs.has("run1"));
    assert.equal(fake.asked("POST", "/api/runs/run1/forget").length, 1);
    // The picture planned stays, and a second Run makes another run.
    assert.equal(planned.made[0].freed, 0);
    assert.equal(solver.id, null);
    fake.refuse = null;
    solver.postMessage({ type: "run", id: 2 });
    await until(() => sent.some((m) => m.type === "started"));
    assert.equal(sent.find((m) => m.type === "started").id, "run2");
    assert.equal(fake.runs.get("run2").phase, "running");
  } finally {
    fake.close();
  }
});

test("a start the server refuses as it sets the run up (400), or with a file still needed (409), is said in its words and forgotten", async () => {
  const fake = runsServer();
  try {
    for (const [status, error, words] of [
      [400, "unphysical model at node [3, 0, 7]: vs 3000 m/s ≥ vp 2000 m/s", "the configuration has a problem: unphysical model at node [3, 0, 7]: vs 3000 m/s ≥ vp 2000 m/s"],
      [409, "upload qp.npy first", "upload qp.npy first"],
    ]) {
      const { solver, sent } = fake.solver();
      await setUp(solver, sent);
      fake.refuse = { status, error };
      solver.postMessage({ type: "run", id: 1 });
      await until(() => sent.some((m) => m.type === "error"));
      assert.deepEqual(sent.filter((m) => m.type === "error").map((m) => [m.during, m.message]), [["start", words]]);
      await until(() => fake.runs.size === 0);
    }
    // A model file that isn't there: said, and nothing left.
    const { solver, sent } = fake.solver();
    fake.refuse = null;
    fake.needs = ["nowhere.npy"];
    await setUp(solver, sent, "files.toml");
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "error"));
    assert.match(sent.find((m) => m.type === "error").message, /^fetching the model file nowhere\.npy: 404\b.*\(Open files…\)$/);
    await until(() => fake.runs.size === 0);
  } finally {
    fake.close();
  }
});

test("Pause before Run's start is sent calls Run off: what it made is forgotten, the rest not sent, the picture planned kept", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states, planned } = fake.solver();
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    solver.postMessage({ type: "pause", id: 2 });
    // At once, while the file is still on its way.
    await until(() => !fake.runs.has("run1"));
    fake.holdPut = null;
    release();
    await until(() => states().some((m) => m.id === 2));
    assert.deepEqual(states().slice(1), [
      { type: "state", running: false, id: 1 },
      { type: "state", running: false, id: 2 },
    ]);
    assert.equal(fake.requests.filter((r) => r.method === "PUT").length, 1);
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/start"), []);
    assert.deepEqual(sent.filter((m) => m.type === "started" || m.type === "error"), []);
    // Still the configuration planned: its picture, and Run makes its run.
    assert.equal(planned.made[0].freed, 0);
    solver.live = true;
    solver.postMessage({ type: "view", view: { plane: "xz", index: 0 } });
    await until(() => sent.some((m) => m.type === "frame"));
    assert.equal(sent.find((m) => m.type === "frame").step, 0);
    solver.postMessage({ type: "run", id: 3 });
    await until(() => sent.some((m) => m.type === "started"));
    assert.equal(fake.runs.get("run2").phase, "running");
  } finally {
    fake.close();
  }
});

test("Pause while the server makes Run's run calls Run off, and the run made is forgotten once it is", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    const [create, release] = held();
    fake.holdCreate = create;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "POST" && r.path === "/api/runs"));
    solver.postMessage({ type: "pause", id: 2 });
    fake.holdCreate = null;
    release();
    await until(() => states().some((m) => m.id === 2));
    await until(() => fake.runs.size === 0);
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/start"), []);
    assert.deepEqual(sent.filter((m) => m.type === "started" || m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Pause while Run's request to make its run goes unanswered is answered at once, as is the next Run; the run, once made, is forgotten", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    // A slow line, or a tunnel that died with the request on it.
    const [create, release] = held();
    fake.holdCreate = create;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", "/api/runs").length);
    solver.postMessage({ type: "pause", id: 2 });
    await until(() => states().some((m) => m.id === 2), 1000);
    // Another configuration, and its Run, aren't held up by it either.
    fake.holdCreate = null;
    await setUp(solver, sent, "page.toml", "# another");
    solver.postMessage({ type: "run", id: 3 });
    await until(() => states().some((m) => m.id === 3), 1000);
    assert.equal(sent.filter((m) => m.type === "started").length, 1);
    const ran = sent.find((m) => m.type === "started").id;
    // Its answer, when it comes, names a run nobody will start: forgotten.
    release();
    await until(() => fake.runs.size === 1);
    assert.deepEqual([...fake.runs.keys()], [ran]);
    assert.equal(fake.runs.get(ran).phase, "running");
    await sleep(20);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

for (const [what, callOff] of [
  ["Pause", (solver) => solver.postMessage({ type: "pause", id: 2 })],
  ["another configuration shown", (solver) => solver.postMessage({ type: "load", toml: "# another", name: "page.toml" })],
  ["the page going", (solver) => solver.leave()],
]) {
  test(`${what} while Run's model file goes unanswered gives the file's request up: Run is answered at once, and nothing is left`, async () => {
    const fake = runsServer();
    try {
      const { solver, sent, states } = fake.solver();
      await setUp(solver, sent, "files.toml");
      const [put] = held();
      fake.holdPut = put;
      solver.postMessage({ type: "run", id: 1 });
      await until(() => fake.requests.some((r) => r.method === "PUT"));
      callOff(solver);
      await until(() => states().some((m) => m.id === 1), 1000);
      const [request] = fake.requests.filter((r) => r.method === "PUT");
      assert.equal(request.options.signal?.aborted, true, "the file is still on its way to a run forgotten");
      await until(() => fake.runs.size === 0);
      if (what === "Pause") await until(() => states().some((m) => m.id === 2), 1000);
      if (what.startsWith("another")) await until(() => sent.filter((m) => m.type === "loaded").length === 2);
      // Another Run makes its run.
      fake.holdPut = null;
      if (what === "the page going") await setUp(solver, sent, "files.toml");
      solver.postMessage({ type: "run", id: 3 });
      await until(() => states().some((m) => m.id === 3), 1000);
      assert.equal(sent.find((m) => m.type === "started")?.id, "run2");
      assert.deepEqual(sent.filter((m) => m.type === "error"), []);
    } finally {
      fake.close();
    }
  });
}

test("Pause after Run's start is sent pauses the run once it has started", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    const [start, release] = held();
    fake.holdStart = start;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", "/api/runs/run1/start").length);
    solver.postMessage({ type: "pause", id: 2 });
    assert.equal(solver.leave(), false, "a run whose start is on its way is the visitor's");
    fake.holdStart = null;
    release();
    await until(() => states().some((m) => m.id === 2));
    assert.deepEqual(
      fake.requests.filter((r) => r.method === "POST").map((r) => r.path.split("/").at(-1)),
      ["runs", "start", "pause"],
    );
    assert.deepEqual(states().filter((m) => m.id), [
      { type: "state", running: true, id: 1 },
      { type: "state", running: false, id: 2 },
    ]);
    assert.equal(fake.runs.get("run1").phase, "paused");
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/forget"), []);
  } finally {
    fake.close();
  }
});

test("a configuration shown while Run's model file is on its way: Run is called off, what it made forgotten, nothing more said of it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    assert.equal(await setUp(solver, sent), null);
    // At once: nothing of it is drawn.
    await until(() => !fake.runs.has("run1"));
    fake.holdPut = null;
    release();
    await until(() => states().some((m) => m.id === 1));
    assert.deepEqual(said(sent), ["loaded", "state false", "loaded", "state false", "state 1 false"]);
    assert.equal(fake.requests.filter((r) => r.method === "PUT").length, 1);
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/start"), []);
    assert.equal(solver.id, null);
  } finally {
    fake.close();
  }
});

// Run's own run deleted from the list of runs while its model file is on its way calls Run
// off, as a load does.
test("Run's run deleted while Run's model file is on its way: Run is called off, what it made forgotten, nothing more said of it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    // Only Run's first file is held.
    fake.holdPut = null;
    solver.postMessage({ type: "delete", id: "run1" });
    await until(() => sent.some((m) => m.type === "deleted"));
    release();
    await until(() => states().some((m) => m.id === 1));
    await sleep(20);
    assert.deepEqual(said(sent), ["loaded", "state false", "state 1 false", "deleted run1"]);
    assert.ok(!fake.runs.has("run1"));
    assert.equal(fake.requests.filter((r) => r.method === "PUT" && r.path.startsWith("/api/runs/run1/")).length, 1);
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/start"), []);
    assert.equal(solver.id, null);
  } finally {
    fake.close();
  }
});

// An inversion on a run server runs beside the run (app.js's `inversionSolver` pauses nothing
// there), and attached it puts its start in the editor, not in place of what is shown: it
// replaces neither the configuration shown nor Run making its run.
const INVERSIONS = [
  ["an inversion started", (solver) => solver.postMessage({ type: "invert", start: "# its start", truth: "# its truth", name: "fwi.toml" })],
  ["an inversion attached", (solver) => solver.postMessage({ type: "attach", id: "fwi" })],
];
const doneInversion = { id: "fwi", name: "sphere.toml", kind: "inversion", phase: "done", step: 12, total_steps: 12, live: false, started: true, info: {}, inversion: { stage: "done" } };
const inversionSaid = (m) => ["inversion", "inversionAttached", "inversionFrame"].includes(m.type);

for (const [what, invert] of INVERSIONS) {
  for (const waits of ["model file", "start"]) {
    test(`${what} while Run's ${waits} is on its way leaves Run be: its run is made, started and followed`, async () => {
      const fake = runsServer();
      try {
        fake.runs.set("fwi", { ...doneInversion });
        const { solver, sent, states } = fake.solver();
        await setUp(solver, sent, "files.toml");
        const [hold, release] = held();
        if (waits === "start") fake.holdStart = hold;
        else fake.holdPut = hold;
        solver.postMessage({ type: "run", id: 1 });
        await until(() => (waits === "start" ? fake.asked("POST", "/api/runs/run1/start").length : fake.requests.some((r) => r.method === "PUT")));
        fake.holdStart = fake.holdPut = null;
        invert(solver);
        await until(() => sent.some(inversionSaid));
        release();
        await until(() => states().some((m) => m.id === 1));
        assert.deepEqual(said(sent.filter((m) => !inversionSaid(m))).slice(0, 4), ["loaded", "state false", "started run1", "state 1 true"]);
        assert.equal(solver.id, "run1");
        assert.equal(fake.runs.get("run1").phase, "running");
        assert.deepEqual(fake.asked("POST", "/api/runs/run1/forget"), []);
      } finally {
        fake.close();
      }
    });
  }

  for (const shown of ["planned", "set up to show"]) {
    const being = shown === "planned" ? "planned" : "set up on the server to show it";
    test(`${what} while a configuration is being ${being} leaves it be: it is shown, ready to run`, async () => {
      const fake = runsServer();
      try {
        fake.runs.set("fwi", { ...doneInversion });
        const base = planner({ fallback: shown === "planned" ? null : "large" });
        const [wait, go] = held();
        // A survey in pieces, a model file fetched; or the set-up of the run to show it.
        const planned = Object.assign(async (toml, options) => {
          if (shown === "planned") await wait;
          return base(toml, options);
        }, base);
        if (shown !== "planned") fake.holdStart = wait;
        const { solver, sent } = fake.solver({ planned });
        solver.postMessage({ type: "load", toml: "# a configuration", name: "page.toml" });
        if (shown === "planned") await sleep(10);
        else await until(() => fake.requests.some((r) => r.path.endsWith("/start")));
        // Only the set-up's start is held, not the inversion's.
        fake.holdStart = null;
        invert(solver);
        await until(() => sent.some(inversionSaid));
        go();
        await until(() => sent.some((m) => m.type === "loaded"), 1000);
        const loaded = sent.find((m) => m.type === "loaded");
        assert.deepEqual(said(sent.filter((m) => !inversionSaid(m))), [shown === "planned" ? "loaded" : `loaded ${loaded.id}`, "state false"]);
        if (shown !== "planned") assert.equal(solver.id, loaded.id);
        solver.postMessage({ type: "run", id: 1 });
        await until(() => sent.some((m) => m.type === "state" && m.id === 1));
        const made = sent.find((m) => m.type === "started")?.id;
        assert.deepEqual(said(sent.filter((m) => !inversionSaid(m))).slice(2, 4), shown === "planned" ? [`started ${made}`, "state 1 true"] : ["state 1 true", "state true"]);
        assert.equal(fake.runs.get(made ?? loaded.id).phase, "running");
      } finally {
        fake.close();
      }
    });
  }
}

test("Run whose request to make its run lost its answer asks again for the same run, by its key: one run made, started and followed", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    fake.loseCreate = true;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => states().some((m) => m.id === 1), 5000);
    assert.deepEqual(said(sent).filter((s) => !s.startsWith("reconnecting")).slice(0, 4), ["loaded", "state false", "started run1", "state 1 true"]);
    assert.deepEqual([...fake.runs.keys()], ["run1"]);
    assert.equal(fake.runs.get("run1").phase, "running");
    const keyOf = (r) => new URLSearchParams(r.query).get("key");
    const posts = fake.asked("POST", "/api/runs");
    assert.equal(posts.length, 2);
    assert.match(keyOf(posts[0]) ?? "", /^[0-9a-f]{32}$/);
    assert.equal(keyOf(posts[1]), keyOf(posts[0]));
    // Another configuration's Run makes another run, by another key.
    solver.postMessage({ type: "load", toml: "# another", name: "other.toml" });
    await until(() => sent.filter((m) => m.type === "loaded").length === 2);
    solver.postMessage({ type: "run", id: 2 });
    await until(() => states().some((m) => m.id === 2));
    assert.deepEqual([...fake.runs.keys()], ["run1", "run2"]);
    assert.notEqual(keyOf(fake.asked("POST", "/api/runs")[2]), keyOf(posts[0]));
  } finally {
    fake.close();
  }
});

test("a configuration shown while Run's start is on its way leaves that run, started, to run, and says nothing more of it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    const [start, release] = held();
    fake.holdStart = start;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", "/api/runs/run1/start").length);
    await setUp(solver, sent);
    fake.holdStart = null;
    release();
    await until(() => states().some((m) => m.id === 1));
    await sleep(20);
    assert.deepEqual(said(sent), ["loaded", "state false", "loaded", "state false", "state 1 false"]);
    // The visitor's started run: kept, running (D7).
    assert.equal(fake.runs.get("run1").phase, "running");
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/forget"), []);
    assert.equal(solver.id, null);
    assert.ok(!solver.polling);
    // And the configuration shown now is Run's to make.
    solver.postMessage({ type: "run", id: 2 });
    await until(() => sent.some((m) => m.type === "started"));
    assert.equal(sent.find((m) => m.type === "started").id, "run2");
  } finally {
    fake.close();
  }
});

test("A: a run attached while Run's start is on its way is the one followed; Run's run, started, is left to run", async () => {
  const fake = runsServer();
  try {
    fake.runs.set("other", {
      ...{ id: "other", name: "other.toml", kind: "forward", phase: "paused", step: 5, total_steps: 100, time: 0, speed: 0 },
      ...{ needs: [], info: { steps: 100, of: "other" }, live: true, started: true },
    });
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    const [start, release] = held();
    fake.holdStart = start;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", "/api/runs/run1/start").length);
    solver.postMessage({ type: "attach", id: "other" });
    await until(() => sent.some((m) => m.type === "loaded" && m.id === "other"));
    fake.holdStart = null;
    release();
    await until(() => states().some((m) => m.id === 1));
    await sleep(20);
    // Run is answered as the run attached takes its place, not once its start is.
    assert.deepEqual(said(sent), ["loaded", "state false", "state 1 false", "loaded other", "state false"]);
    assert.equal(solver.id, "other");
    assert.equal(fake.runs.get("run1").phase, "running");
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/forget"), []);
    assert.deepEqual(fake.requests.filter((r) => r.method === "GET" && r.path.startsWith("/api/runs/run1")), []);
  } finally {
    fake.close();
  }
});

test("B: going while Run's model file is on its way calls Run off and has the server forget what it made, sent to outlive the page", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states, planned } = fake.solver();
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    assert.equal(solver.leave(), true);
    await until(() => !fake.runs.has("run1"));
    const [forget] = fake.asked("POST", "/api/runs/run1/forget");
    assert.equal(forget.options.keepalive, true, "a request without keepalive may die with the page");
    // The configuration planned goes with Run: brought back, the page plans it again.
    assert.equal(planned.made[0].freed, 1);
    fake.holdPut = null;
    release();
    await until(() => states().some((m) => m.id === 1));
    assert.equal(fake.requests.filter((r) => r.method === "PUT").length, 1);
    assert.deepEqual(fake.asked("POST", "/api/runs/run1/start"), []);
    assert.deepEqual(sent.filter((m) => m.type === "started" || m.type === "error"), []);
    // Brought back from the back-forward cache, the page plans its configuration again, and
    // the run gone is asked about no more.
    assert.equal(await setUp(solver, sent, "files.toml"), null);
    assert.equal(fake.asked("POST", "/api/runs/run1/forget").length, 1);
    assert.equal(planned.made[0].freed, 1);
  } finally {
    fake.close();
  }
});

test("C: a view changed while Run's model file is on its way draws the run planned and asks the server nothing", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    solver.live = true;
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    const from = fake.requests.length;
    solver.postMessage({ type: "view", view: { field: "vz", plane: "xz", index: 1, gather: null } });
    await until(() => sent.some((m) => m.type === "frame"));
    await sleep(20);
    assert.deepEqual(fake.requests.slice(from), []);
    const f = sent.find((m) => m.type === "frame");
    assert.deepEqual([f.step, f.totalSteps, f.underlays.map((u) => u.key)], [0, 100, ["xz 1"]]);
    fake.holdPut = null;
    release();
    await until(() => sent.some((m) => m.type === "started"));
  } finally {
    fake.close();
  }
});

test("going before Run asks the server nothing and lets nothing go; going after asks nothing either", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.solver();
    await setUp(solver, sent);
    assert.equal(solver.leave(), false);
    assert.equal(planned.made[0].freed, 0);
    // A page brought back has the configuration still: Run makes its run.
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "started"));
    assert.equal(solver.leave(), false);
    assert.deepEqual(fake.requests.filter((r) => r.path.endsWith("/forget")), []);
  } finally {
    fake.close();
  }
});

test("a Pause pressed before Run had made its run, answered after a run is attached, pauses nothing of it", async () => {
  const fake = runsServer();
  try {
    fake.runs.set("other", {
      ...{ id: "other", name: "other.toml", kind: "forward", phase: "running", step: 5, total_steps: 100, time: 0, speed: 0 },
      ...{ needs: [], info: { steps: 100 }, live: true, started: true },
    });
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    const [start, release] = held();
    fake.holdStart = start;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", "/api/runs/run1/start").length);
    // Pressed for the configuration shown, whose Run's start is sent: it waits for Run.
    solver.postMessage({ type: "pause", id: 2 });
    solver.postMessage({ type: "attach", id: "other" });
    await until(() => sent.some((m) => m.type === "loaded" && m.id === "other"));
    fake.holdStart = null;
    release();
    await until(() => states().some((m) => m.id === 2));
    assert.deepEqual(states().find((m) => m.id === 2), { type: "state", running: false, id: 2 });
    assert.deepEqual(fake.asked("POST", "/api/runs/other/pause"), [], "the run attached since was paused");
    assert.equal(fake.runs.get("other").phase, "running");
  } finally {
    fake.close();
  }
});

test("a Run pressed again before Run had made its run, answered after a run is attached, runs nothing of it", async () => {
  const fake = runsServer();
  try {
    fake.runs.set("other", {
      ...{ id: "other", name: "other.toml", kind: "forward", phase: "paused", step: 5, total_steps: 100, time: 0, speed: 0 },
      ...{ needs: [], info: { steps: 100 }, live: true, started: true },
    });
    const { solver, sent, states } = fake.solver();
    await setUp(solver, sent);
    const [start, release] = held();
    fake.holdStart = start;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", "/api/runs/run1/start").length);
    solver.postMessage({ type: "run", id: 2 });
    solver.postMessage({ type: "attach", id: "other" });
    await until(() => sent.some((m) => m.type === "loaded" && m.id === "other"));
    fake.holdStart = null;
    release();
    await until(() => states().some((m) => m.id === 2));
    assert.deepEqual(states().find((m) => m.id === 2), { type: "state", running: false, id: 2 });
    assert.deepEqual(fake.asked("POST", "/api/runs/other/resume"), [], "the run attached since was run");
    assert.equal(fake.runs.get("other").phase, "paused");
    // Only the one run made.
    assert.deepEqual([...fake.runs.keys()].sort(), ["other", "run1"]);
  } finally {
    fake.close();
  }
});

test("the configuration planned is freed once: by the next, Run's start, an attach, the page going during Run, the solver's end", async () => {
  const fake = runsServer();
  try {
    fake.runs.set("other", {
      ...{ id: "other", name: "other.toml", kind: "forward", phase: "done", step: 100, total_steps: 100, time: 0, speed: 0 },
      ...{ needs: [], info: { steps: 100 }, live: true, started: true },
    });
    const { solver, sent, planned } = fake.solver();
    const freed = () => planned.made.map((p) => p.freed);
    await setUp(solver, sent);
    await setUp(solver, sent);
    assert.deepEqual(freed(), [1, 0]);
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "started"));
    assert.deepEqual(freed(), [1, 1]);
    await setUp(solver, sent);
    solver.postMessage({ type: "attach", id: "other" });
    await until(() => sent.some((m) => m.type === "loaded" && m.id === "other"));
    assert.deepEqual(freed(), [1, 1, 1]);
    await setUp(solver, sent, "files.toml");
    const [put, release] = held();
    fake.holdPut = put;
    solver.postMessage({ type: "run", id: 2 });
    await until(() => fake.requests.some((r) => r.method === "PUT"));
    solver.leave();
    fake.holdPut = null;
    release();
    await until(() => sent.some((m) => m.type === "state" && m.id === 2));
    assert.deepEqual(freed(), [1, 1, 1, 1]);
    await setUp(solver, sent);
    solver.terminate();
    assert.deepEqual(freed(), [1, 1, 1, 1, 1]);
    // A load the next replaced before it was planned frees what it planned once it is.
    const late = fake.solver();
    late.solver.postMessage({ type: "load", toml: "# first", name: "a.toml" });
    await setUp(late.solver, late.sent);
    assert.deepEqual(late.planned.made.map((p) => p.freed), [1, 0]);
    assert.equal(late.sent.filter((m) => m.type === "loaded").length, 1);
  } finally {
    fake.close();
  }
});

test("a configuration planned is given up once another is shown, and not before", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.solver();
    await setUp(solver, sent, "one.toml");
    const [first] = planned.abandoned;
    assert.equal(first(), false);
    await setUp(solver, sent, "two.toml");
    assert.deepEqual(planned.abandoned.map((abandoned) => abandoned()), [true, false]);
  } finally {
    fake.close();
  }
});

test("a configuration that can't run is refused in the plan's words, asking the server nothing", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    await setUp(solver, sent, "page.toml", "# unphysical");
    assert.deepEqual(said(sent), ["state false", "error load unphysical model at node [0, 0, 0]: vs 3000 m/s ≥ vp 2000 m/s"]);
    assert.deepEqual(
      fake.requests.map((r) => `${r.method} ${r.path}`),
      ["GET /api/info"],
    );
  } finally {
    fake.close();
  }
});

test("a configuration the page can't plan is set up on the server, paused, to show it, the info list saying why", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, planned } = fake.showing();
    const id = await setUp(solver, sent);
    const loaded = sent.find((m) => m.type === "loaded");
    assert.deepEqual([loaded.id, loaded.note], [id, "These model files are too large for this page to plan; the server sets the run up to show it."]);
    assert.deepEqual([fake.runs.get(id).phase, fake.runs.get(id).started], ["paused", false]);
    assert.deepEqual(
      fake.requests.filter((r) => r.method !== "GET").map((r) => `${r.method} ${r.path}${r.query}`),
      ["POST /api/runs?name=page.toml", `POST /api/runs/${id}/start?paused=true`],
    );
    // Layers that are unphysical under spheres: the set-up says whether they show.
    planned.fallback = "spheres";
    const next = await setUp(solver, sent);
    assert.equal(
      sent.filter((m) => m.type === "loaded").at(-1).note,
      "Its layers alone are unphysical, and only setting it up can say whether its spheres cover them; the server sets the run up to show it.",
    );
    await until(() => !fake.runs.has(id));
    // Run runs the run set up.
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "state" && m.id === 1));
    assert.equal(fake.asked("POST", `/api/runs/${next}/resume`).length, 1);
    assert.equal(fake.runs.get(next).phase, "running");
    assert.deepEqual(sent.filter((m) => m.type === "started" || m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("going, the page has the server forget the run it set up to show and never started, sent to outlive it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.showing();
    const id = await setUp(solver, sent);
    assert.equal(fake.runs.get(id).phase, "paused");
    assert.equal(solver.leave(), true);
    await until(() => !fake.runs.has(id));
    const [forget] = fake.asked("POST", `/api/runs/${id}/forget`);
    assert.equal(forget.options.keepalive, true, "a request without keepalive may die with the page");
    assert.deepEqual(fake.asked("DELETE", `/api/runs/${id}`), []);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a run the page let go as it went is not asked about again when the page sets another up", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.showing();
    const id = await setUp(solver, sent);
    assert.equal(solver.leave(), true);
    // Brought back from the back-forward cache, the page sets its configuration up again.
    const again = await setUp(solver, sent);
    assert.notEqual(again, id);
    assert.equal(fake.asked("POST", `/api/runs/${id}/forget`).length, 1, "the run gone is forgotten once, without a 404");
    assert.ok(fake.runs.has(again));
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run on the run the page set up to show, once the server has forgotten it, has the page set it up again", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    // Nobody asked about it for an hour: the server forgot it.
    fake.runs.delete(id);
    solver.postMessage({ type: "view", view: { plane: "xz" } });
    solver.postMessage({ type: "run", id: 1 });
    await until(() => states().some((m) => m.id === 1));
    assert.deepEqual(states().find((m) => m.id === 1), { type: "state", running: false, id: 1, forgotten: true });
    assert.deepEqual(sent.filter((m) => m.type === "error"), [], "neither the picture nor Run is an error");
    // Let go: set up again, the run before isn't asked to be forgotten.
    await setUp(solver, sent);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), []);
  } finally {
    fake.close();
  }
});

test("Run on the run the page set up to show, interrupted by a restart before anyone started it, has the page set it up again", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    // The server stopped and started again: the run, never started, is interrupted.
    Object.assign(fake.runs.get(id), { phase: "interrupted", live: false, error: "the server stopped during the run" });
    solver.postMessage({ type: "run", id: 1 });
    await until(() => states().some((m) => m.id === 1));
    assert.deepEqual(states().find((m) => m.id === 1), { type: "state", running: false, id: 1, forgotten: true });
    assert.deepEqual(sent.filter((m) => m.type === "error"), [], "Run is no error");
    // It can't be run, and has nothing to keep: the server is asked to forget it.
    await until(() => !fake.runs.has(id));
    // Let go: set up again, the run before isn't asked about again.
    await setUp(solver, sent);
    assert.equal(fake.asked("POST", `/api/runs/${id}/forget`).length, 1);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run, then Pause before Run's answer, on the run set up again: Run answered `forgotten`, Pause as on no run", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    Object.assign(fake.runs.get(id), { phase: "interrupted", live: false, error: "the server stopped during the run" });
    solver.postMessage({ type: "run", id: 1 });
    solver.postMessage({ type: "pause", id: 2 });
    await until(() => states().some((m) => m.id === 2));
    // The page sets the configuration up again on the first, though the second is the latest
    // request (app.js), and runs it only if that is a Run: the solver has no run left.
    assert.deepEqual(
      states().filter((m) => m.id !== undefined),
      [
        { type: "state", running: false, id: 1, forgotten: true },
        { type: "state", running: false, id: 2 },
      ],
    );
    assert.equal(solver.id, null);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/pause`), [], "the run let go is asked nothing more");
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("another page's run, interrupted before anyone started it, attaches as not started, and Run sets it up again here, leaving it be", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    fake.runs.set("theirs", {
      ...{ id: "theirs", name: "explosion.toml", kind: "forward", phase: "interrupted", step: 0, total_steps: 100, time: 0, speed: 0 },
      ...{ needs: [], info: { steps: 100 }, live: false, started: false, error: "the server stopped during the run" },
    });
    solver.postMessage({ type: "attach", id: "theirs" });
    await until(() => states().length);
    // It never ran, so nothing stopped: as the list says, "not started".
    assert.deepEqual(states(), [{ type: "state", running: false, done: false }]);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
    solver.postMessage({ type: "run", id: 1 });
    await until(() => states().some((m) => m.id === 1));
    assert.deepEqual(states().find((m) => m.id === 1), { type: "state", running: false, id: 1, forgotten: true });
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
    // Planned again as this page's, and Run makes its run; the other page's is that page's to
    // forget, or the server's in its time.
    await setUp(solver, sent);
    solver.postMessage({ type: "run", id: 2 });
    await until(() => sent.some((m) => m.type === "started"));
    await sleep(20);
    assert.deepEqual(fake.asked("POST", "/api/runs/theirs/forget"), []);
    assert.ok(fake.runs.has("theirs"));
  } finally {
    fake.close();
  }
});

test("Run on a run started, then interrupted by a restart, says it stopped, and keeps it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    const id = await runUp(solver, sent);
    solver.postMessage({ type: "pause", id: 2 });
    await until(() => states().some((m) => m.id === 2));
    // Its results so far are on the server: not the page's to set up again or forget.
    Object.assign(fake.runs.get(id), { phase: "interrupted", live: false, error: "the server stopped during the run" });
    solver.postMessage({ type: "run", id: 3 });
    await until(() => sent.some((m) => m.type === "error"));
    assert.deepEqual(
      sent.filter((m) => m.type === "error").map((m) => [m.during, m.message]),
      [["run", "the server stopped during the run"]],
    );
    assert.ok(!states().some((m) => m.forgotten));
    assert.equal(solver.leave(), false);
    await sleep(20);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), []);
    assert.ok(fake.runs.has(id));
  } finally {
    fake.close();
  }
});

test("Run on the run the page set up to show, started unseen by another client, then interrupted, says it stopped, and keeps it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    // Run by another client, which the page didn't see (it polls no paused run), then
    // interrupted by a restart: its results so far are on the server, not the page's to
    // set up again or forget.
    Object.assign(fake.runs.get(id), { phase: "interrupted", started: true, step: 40, live: false, error: "the server stopped during the run" });
    solver.postMessage({ type: "run", id: 1 });
    await until(() => sent.some((m) => m.type === "error"));
    assert.deepEqual(
      sent.filter((m) => m.type === "error").map((m) => [m.during, m.message]),
      [["run", "the server stopped during the run"]],
    );
    assert.ok(!states().some((m) => m.forgotten));
    assert.equal(solver.leave(), false);
    await sleep(20);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), []);
  } finally {
    fake.close();
  }
});

test("Pause on the run the page set up to show, interrupted before anyone started it, is answered with its state, and keeps it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    Object.assign(fake.runs.get(id), { phase: "interrupted", live: false, error: "the server stopped during the run" });
    // Pause asks to run nothing: the run stays the page's, ready to run, until Run.
    solver.postMessage({ type: "pause", id: 1 });
    await until(() => states().some((m) => m.id === 1));
    assert.deepEqual(states().find((m) => m.id === 1), { type: "state", running: false, done: false, id: 1 });
    assert.equal(solver.id, id);
    await sleep(20);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), []);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run on the run interrupted, its status on its way as the page sets another up, leaves the new one be", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    Object.assign(fake.runs.get(id), { phase: "interrupted", live: false, error: "the server stopped during the run" });
    const [status, release] = held();
    fake.holdStatus = status;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("GET", `/api/runs/${id}`).length);
    const again = await setUp(solver, sent);
    release();
    await sleep(20);
    // The status speaks of a run the page let go: the one it set up since is its run.
    assert.equal(solver.id, again);
    assert.ok(!states().some((m) => m.forgotten));
    assert.ok(fake.runs.has(again));
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("Run on a run started, gone from the server, says so", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    const id = await runUp(solver, sent);
    solver.postMessage({ type: "pause", id: 2 });
    await until(() => states().some((m) => m.id === 2));
    // Deleted by another client: not the page's to set up again.
    fake.runs.delete(id);
    solver.postMessage({ type: "run", id: 3 });
    await until(() => sent.some((m) => m.type === "error"));
    assert.equal(sent.find((m) => m.type === "error").during, "run");
    assert.ok(!states().some((m) => m.forgotten));
  } finally {
    fake.close();
  }
});

test("a run the page sets another up in place of is forgotten once the pictures of it on their way are in", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.showing();
    const id = await setUp(solver, sent);
    const [pictures, release] = held();
    fake.hold = pictures;
    solver.live = true;
    solver.postMessage({ type: "view", view: { plane: "xz" } });
    await until(() => fake.requests.some((r) => r.path === `/api/runs/${id}/section`));
    await setUp(solver, sent);
    await sleep(20);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), [], "not while a picture of it is on its way");
    release();
    await until(() => !fake.runs.has(id));
    assert.deepEqual(fake.missed, [], "a picture found its run gone");
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a view whose status was on its way as the page let its run go asks nothing of it, nor of no run", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.showing();
    const id = await setUp(solver, sent);
    solver.live = true;
    const [status, release] = held();
    fake.holdStatus = status;
    // The page asks for its view as the run is ready, and goes before the status is back.
    solver.postMessage({ type: "view", view: { plane: "xz" } });
    await until(() => fake.asked("GET", `/api/runs/${id}`).length === 1);
    assert.equal(solver.leave(), true);
    release();
    await until(() => !fake.runs.has(id));
    await solver.frames;
    await sleep(20);
    assert.deepEqual(
      fake.requests.filter((r) => /\/(section|underlay|gather|volume)$/.test(r.path)).map((r) => r.path),
      [],
      "a picture asked for of a run let go, or of none (/api/runs/null/…)",
    );
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a run started, running or paused, outlives the page", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.solver();
    const id = await runUp(solver, sent);
    assert.equal(solver.leave(), false);
    solver.postMessage({ type: "pause", id: 2 });
    await until(() => states().some((m) => m.id === 2));
    assert.equal(fake.runs.get(id).phase, "paused");
    assert.equal(solver.leave(), false);
    // Nothing asked of it but to start and pause.
    await sleep(50);
    assert.deepEqual(
      fake.requests.filter((r) => r.path.startsWith(`/api/runs/${id}/`) && r.method !== "GET").map((r) => r.path.split("/").at(-1)),
      ["start", "pause"],
    );
    assert.ok(fake.runs.has(id));
  } finally {
    fake.close();
  }
});

test("a run set up to show whose Run is on its way is not forgotten as the page goes: the visitor started it", async () => {
  const fake = runsServer();
  try {
    const { solver, sent, states } = fake.showing();
    const id = await setUp(solver, sent);
    const [runs, release] = held();
    fake.holdRuns = runs;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", `/api/runs/${id}/resume`).length === 1);
    // A forget sent now could reach the server before the Run, which would then find no run.
    assert.equal(solver.leave(), false);
    release();
    await until(() => states().some((m) => m.id === 1));
    assert.deepEqual(states().find((m) => m.id === 1), { type: "state", running: true, id: 1 });
    assert.equal(fake.runs.get(id)?.phase, "running");
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), []);
  } finally {
    fake.close();
  }
});

test("a run set up to show whose Run is on its way is not forgotten when the page sets another up", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.showing();
    const id = await setUp(solver, sent);
    const [runs, release] = held();
    fake.holdRuns = runs;
    solver.postMessage({ type: "run", id: 1 });
    await until(() => fake.asked("POST", `/api/runs/${id}/resume`).length === 1);
    const next = await setUp(solver, sent);
    release();
    await until(() => fake.runs.get(id)?.phase === "running");
    await sleep(20);
    assert.deepEqual(fake.asked("POST", `/api/runs/${id}/forget`), []);
    // The next one is the page's to forget again.
    assert.equal(solver.leave(), true);
    await until(() => !fake.runs.has(next));
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a run the page set up to show and anyone started since is kept when the page sets another up", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.showing();
    // Never started: replaced, it goes.
    const first = await setUp(solver, sent);
    const second = await setUp(solver, sent);
    await until(() => !fake.runs.has(first));
    // Started by another client (the command line, another page), which the page hasn't seen:
    // the server keeps it.
    Object.assign(fake.runs.get(second), { phase: "running", started: true });
    await setUp(solver, sent);
    await until(() => fake.asked("POST", `/api/runs/${second}/forget`).length === 1);
    await sleep(50);
    assert.equal(fake.runs.get(second)?.phase, "running");
    assert.deepEqual(
      fake.requests.filter((r) => r.method === "DELETE"),
      [],
    );
  } finally {
    fake.close();
  }
});

test("a run in words: its name, kind, how far it is, results only; the name cut short to fit", () => {
  const run = { name: "explosion.toml", kind: "forward", phase: "paused", step: 0, total_steps: 534, live: true, started: false, info: {} };
  const label = (changes, ...fit) => remote.runLabel({ ...run, ...changes }, ...fit);
  assert.equal(label({}), "explosion · not started");
  assert.equal(label({ phase: "running", step: 267, started: true }), "explosion · running, 50%");
  // Not 100% before it is done.
  assert.equal(label({ phase: "paused", step: 533, started: true }), "explosion · paused, 99%");
  assert.equal(label({ phase: "done", step: 534, started: true }), "explosion · done");
  assert.equal(label({ phase: "done", step: 534, started: true, live: false }), "explosion · done · results only");
  assert.equal(label({ phase: "failed", step: 12, started: true, live: false }), "explosion · failed · results only");
  // Never live after a restart, which it says.
  assert.equal(label({ phase: "interrupted", step: 12, started: true, live: false }), "explosion · interrupted");
  // Interrupted before anyone started it, it has no results at all: as it was.
  assert.equal(label({ phase: "interrupted", live: false }), "explosion · not started");
  assert.equal(label({ name: "sphere.toml", kind: "inversion", phase: "running", step: 3, total_steps: 12, started: true }), "sphere · FWI · running, 25%");
  // Too wide: the name goes, a letter at a time, and the rest stays in view.
  const width = (text) => text.length;
  const room = "explosion · done · results only".length - 3;
  const cut = label({ phase: "done", step: 534, started: true, live: false }, room, width);
  assert.equal(cut, "explo… · done · results only");
  assert.ok(width(cut) <= room);
  // At least three letters of it, however narrow.
  assert.equal(label({}, 5, width), "exp… · not started");
});

test("a model file on its way to the server in words, its name cut from its start to fit, else counted, else none", () => {
  const width = (text) => text.length;
  assert.equal(remote.sendingWords({ file: "vp.npy", index: 2, count: 3 }), "Sending vp.npy, 2 of 3");
  assert.equal(remote.sendingWords({ file: "vp.npy", index: 2, count: 3 }, 22, width), "Sending vp.npy, 2 of 3");
  const cut = remote.sendingWords({ file: "25m-smooth1000-vp.npy", index: 1, count: 3 }, 25, width);
  assert.equal(cut, "Sending …0-vp.npy, 1 of 3");
  assert.ok(width(cut) <= 25);
  // Eight characters of it at least ("-rho.npy" tells it from "-vp.npy"); fewer, it is
  // counted, and where that doesn't fit either there are no words for it.
  assert.equal(remote.sendingWords({ file: "25m-smooth1000-vp.npy", index: 1, count: 3 }, 24, width), "Sending 1 of 3");
  assert.equal(remote.sendingWords({ file: "rho.npy", index: 3, count: 3 }, 22, width), "Sending 3 of 3");
  assert.equal(remote.sendingWords({ file: "rho.npy", index: 3, count: 3 }, 13, width), null);
});

test("a run attached whose wavefield the server let go is its results only: progress, no pictures asked for", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    solver.live = true;
    fake.runs.set("old", {
      ...{ id: "old", name: "tiny.toml", kind: "forward", phase: "done", step: 162, total_steps: 162, time: 0.4, speed: 0 },
      ...{ needs: [], info: { steps: 162 }, live: false, started: true },
    });
    solver.postMessage({ type: "attach", id: "old" });
    await until(() => sent.some((m) => m.type === "state"));
    const loaded = sent.find((m) => m.type === "loaded");
    assert.deepEqual([loaded.id, loaded.name, loaded.live, loaded.toml], ["old", "tiny.toml", false, "# its configuration"]);
    const frame = sent.find((m) => m.type === "frame");
    assert.deepEqual([frame.step, frame.totalSteps, frame.section, frame.gather], [162, 162, null, null]);
    assert.deepEqual(sent.find((m) => m.type === "state"), { type: "state", running: false, done: true });
    // A view changed: its progress again, and still nothing asked that needs the wavefield.
    solver.postMessage({ type: "view", view: { field: "vx", gather: "vz" } });
    await until(() => sent.filter((m) => m.type === "frame").length === 2);
    // Its traces, from what it wrote as it ended.
    solver.postMessage({ type: "npy", component: "vz" });
    await until(() => sent.some((m) => m.type === "npy"));
    assert.deepEqual([...sent.find((m) => m.type === "npy").bytes], [1, 2, 3]);
    assert.deepEqual(
      fake.requests.filter((r) => /\/(section|underlay|gather|volume)$/.test(r.path)),
      [],
    );
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("an inversion attached whose pictures the server let go is its results only: a note, no picture asked for", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    // As the page does, which asks for a picture as it hears of the inversion (fwi.js).
    solver.onmessage = ({ data }) => {
      sent.push(data);
      if (data.type === "inversionAttached") solver.postMessage({ type: "inversionView", view: { parameter: "vs" } });
    };
    fake.runs.set("fwi", { id: "fwi", name: "sphere.toml", kind: "inversion", phase: "done", step: 12, total_steps: 12, live: false, started: true, info: {}, inversion: { stage: "done", unknowns: 10 } });
    solver.postMessage({ type: "attach", id: "fwi" });
    await until(() => sent.some((m) => m.type === "inversionFrame"));
    assert.deepEqual(sent.find((m) => m.type === "inversionAttached"), { type: "inversionAttached", id: "fwi", start: "# its configuration", truth: "# its truth", name: "sphere.toml" });
    assert.match(sent.find((m) => m.type === "inversionFrame").note, /^Results only: /);
    // Looked at another way: still nothing asked of the server.
    solver.postMessage({ type: "inversionView", view: { parameter: "vp" } });
    await new Promise((resolve) => setTimeout(resolve, 50));
    assert.deepEqual(fake.requests.filter((r) => r.path.endsWith("/model")), []);
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("deleting the run the page is on lets it go first, deletes it, and says so", async () => {
  const fake = runsServer();
  try {
    const { solver, sent } = fake.solver();
    const id = await runUp(solver, sent);
    solver.postMessage({ type: "pause", id: 2 });
    await until(() => sent.some((m) => m.type === "state" && m.id === 2));
    solver.postMessage({ type: "delete", id });
    await until(() => sent.some((m) => m.type === "deleted"));
    assert.deepEqual(sent.find((m) => m.type === "deleted"), { type: "deleted", id });
    assert.ok(!fake.runs.has(id));
    assert.equal(fake.asked("DELETE", `/api/runs/${id}`).length, 1);
    // Nothing asks after it: not a view change, not the page going.
    const before = fake.requests.length;
    solver.postMessage({ type: "view", view: { field: "vx" } });
    assert.equal(solver.leave(), false);
    await new Promise((resolve) => setTimeout(resolve, 50));
    assert.deepEqual(fake.requests.slice(before), []);
    // One gone already (another client deleted it, or the server forgot it) is as good as deleted.
    fake.runs.set("gone", { id: "gone" });
    fake.runs.delete("gone");
    solver.postMessage({ type: "delete", id: "gone" });
    await until(() => sent.some((m) => m.type === "deleted" && m.id === "gone"));
    assert.deepEqual(sent.filter((m) => m.type === "error"), []);
  } finally {
    fake.close();
  }
});

test("a frame from a server has the largest velocity its pictures say, and none from an older one", async () => {
  const fake = fakeServer();
  try {
    const { solver, sent } = following(fake);
    const frame = async (view) => {
      solver.view = { field: "vz", plane: "xz", index: 2, at: [1, 2, 3], show: "slices", gather: null, ...view };
      await solver.frame(fake.run, () => true, "r1");
      return sent.filter((m) => m.type === "frame").at(-1);
    };
    assert.equal((await frame({})).peak, 0.25);
    fake.peak = "3.5e-7";
    assert.equal((await frame({ plane: "3d", show: "volume" })).peak, 3.5e-7);
    fake.peak = null;
    assert.ok(!("peak" in (await frame({}))), "no peak from a server that doesn't say");
    // Without live pictures a server's frames have no pictures, and so no peak.
    fake.peak = "1";
    solver.live = false;
    assert.ok(!("peak" in (await frame({}))));
  } finally {
    fake.close();
  }
});

test("the model under a section comes as its shade, vp, vs and ρ; an older server's as shade and vp", () => {
  const all = Float32Array.from({ length: 16 }, (_, i) => i);
  const u = underlayOf("xz 3", 2, 2, all);
  assert.deepEqual([u.key, u.width, u.height], ["xz 3", 2, 2]);
  assert.deepEqual([u.shade, u.vp, u.vs, u.rho].map((a) => [...a]), [
    [0, 1, 2, 3],
    [4, 5, 6, 7],
    [8, 9, 10, 11],
    [12, 13, 14, 15],
  ]);
  const old = underlayOf("xz 3", 2, 2, all.slice(0, 8));
  assert.deepEqual([[...old.shade], [...old.vp], old.vs, old.rho], [[0, 1, 2, 3], [4, 5, 6, 7], null, null]);
});
