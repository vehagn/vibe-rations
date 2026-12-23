// The built page (web/dist) served by `vibe-rations serve` (target/release/vibe-rations, or
// VIBE_RATIONS_BIN), which hands it the server's solver (remote.js): a configuration planned
// on the page and made a run on the server at the first Run, named after the Plan tab's file,
// with the server's step total; a run the server says is running already when the page asks
// to run it, a connection lost while following a run or pausing it, and a configuration
// applied while a status of the run before is on its way. Skipped, saying why, when the binary isn't built:
// `cargo build --release` first. `just web-e2e` runs it with the others.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";
import { DIST } from "./serve.mjs";

const BIN = process.env.VIBE_RATIONS_BIN ?? fileURLToPath(new URL("../../target/release/vibe-rations", import.meta.url));
const missing = existsSync(BIN) ? false : `${BIN} isn't built: \`cargo build --release\` (or set VIBE_RATIONS_BIN)`;
const SLOW = { timeout: 240_000, skip: missing };
const tiny = await readFile(new URL("fixtures/tiny.toml", import.meta.url), "utf8");
// The 3D explosion example, five times as long: still running for as long as a test needs.
const long = (await readFile(new URL("../../examples/explosion.toml", import.meta.url), "utf8")).replace(
  /^duration = 0\.8\b/m,
  "duration = 4.0",
);
assert.match(long, /^duration = 4\.0/m);
// And fifteen times: a test that waits out the page's patience (20 s) finds it still running.
const longer = long.replace(/^duration = 4\.0/m, "duration = 12.0");

let browser, server, data, url;

before(async () => {
  if (missing) return;
  data = mkdtempSync(join(tmpdir(), "vibe-rations-runs-"));
  server = spawn(BIN, ["serve", "--listen", "127.0.0.1:0", "--data", data, "--page", process.env.WEB_DIST ?? DIST], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  // It says where it listens on stderr: "serving on http://127.0.0.1:<port>: …".
  url = await new Promise((resolve, reject) => {
    const lines = createInterface({ input: server.stderr });
    lines.on("line", (line) => {
      const found = line.match(/serving on (http:\/\/[^\s:]+:\d+)/);
      if (found) resolve(`${found[1]}/`);
    });
    server.on("exit", (code) => reject(new Error(`vibe-rations serve exited (${code}) before it listened`)));
    server.on("error", reject);
  });
  browser = await lib.playwright().chromium.launch();
});

after(async () => {
  await browser?.close();
  server?.kill();
  if (data) rmSync(data, { recursive: true, force: true });
});

/// Opens the page on the server with the 3D explosion example, which runs there for a while: the
/// 2D one the page starts with is over in a moment on a server, which keeps no pace.
const withPage = (name, options, check) =>
  lib.withPage(browser, url, name, { query: "?example=explosion", ...options }, check);

/// The server's API, from here.
const api = async (method, path) => {
  const response = await fetch(new URL(path, url), { method });
  return { status: response.status, body: await response.json() };
};

/// The newest run on the server.
const newest = async () => (await api("GET", "api/runs")).body[0];

test("served by vibe-rations serve, the page runs on the server, the run made at Run and named after its file", SLOW, () =>
  withPage("server", {}, async (page) => {
    await lib.waitReady(page);
    assert.ok(await page.isVisible("#compute"));
    assert.match(await page.textContent("#stat-threads"), /on the server$/);
    await page.click("#tab-plan");
    // Planned for the server that served the page.
    assert.equal(await page.inputValue("#plan-target"), "server");
    await page.click(".plan-flags summary");
    await page.fill("#command-file", "named.toml");
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    // Shown, planned on the page: nothing on the server until Run.
    assert.deepEqual((await api("GET", "api/runs")).body.filter((r) => r.name === "named.toml"), []);
    await page.click("#tab-run");
    const ran = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: ran });
    const statuses = await page.evaluate((from) => window.__statuses.slice(from), ran);
    assert.deepEqual(
      statuses.filter((s, i) => s !== statuses[i - 1]).slice(0, 2),
      ["Setting up on the server", "Running"],
      statuses.join(", "),
    );
    const run = await newest();
    assert.equal(run.name, "named.toml");
    assert.deepEqual([run.phase, run.started], ["done", true]);
  }),
);

test("Run takes the server's step total where spheres hide a layer the plan counts", SLOW, () =>
  withPage("server-steps", {}, async (page) => {
    await lib.waitReady(page);
    // web/src/planned.rs's case b: a thin fast layer a sphere covers whole, which the plan
    // counts in the time step and a set-up doesn't.
    const caseB = [
      "[grid]\npoints = [41, 37, 33]\nspacing = 10.0\n[time]\nduration = 0.05",
      "[boundary]\npml_width = 6\nfree_surface = true",
      ...[
        [0, 2000, 1000, 2000],
        [95, 4800, 2600, 2600],
        [115, 2200, 1100, 2050],
      ].map(([top, vp, vs, rho]) => `[[model.layer]]\ntop = ${top}.0\nvp = ${vp}.0\nvs = ${vs}.0\nrho = ${rho}.0`),
      "[[model.sphere]]\ncenter = [200.0, 180.0, 105.0]\nradius = 270.2313823384332\nvp = 2500.0\nvs = 1300.0\nrho = 2100.0",
      '[[source]]\nposition = [200.0, 180.0, 160.0]\nexplosion = 1e12\nwavelet = { kind = "ricker", frequency = 25.0 }',
      '[receivers]\ncomponents = ["vz"]\n[[receivers.line]]\nfrom = [80.0, 180.0, 0.0]\nto = [320.0, 180.0, 0.0]\ncount = 9',
    ].join("\n");
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, caseB);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    const planned = await lib.steps(page);
    const plannedRow = await page.evaluate(() => [...document.querySelectorAll("#info dt")].find((dt) => dt.textContent === "Steps").nextSibling.textContent);
    const ran = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: ran });
    const run = await newest();
    // The server's own total, not the plan's: the step counter, the info and "Run again".
    assert.notEqual(run.total_steps, planned[1], `the plan's ${planned[1]} steps are the set-up's`);
    assert.deepEqual(await lib.steps(page), [run.total_steps, run.total_steps]);
    const row = await page.evaluate(() => [...document.querySelectorAll("#info dt")].find((dt) => dt.textContent === "Steps").nextSibling.textContent);
    assert.match(row, new RegExp(`^${run.total_steps} to `));
    assert.notEqual(row, plannedRow);
    assert.equal(await page.textContent("#run"), "Run again");
  }),
);

test("a configuration with model files gets its memory on the server, planned on the page", SLOW, () =>
  withPage("server-files-memory", { query: "?example=marmousi2-2d" }, async (page) => {
    await lib.waitReady(page);
    // Where the build has Marmousi2's files.
    if ((await page.inputValue("#example")) !== "marmousi2-2d.toml") return;
    await lib.waitUntil(page, "the memory line", () => /^Memory: .* of the server's .* available$/.test(document.querySelector("#memory-total").textContent));
    // All of it (the command line's estimate, a volume snapshot's copy too), as the plan says.
    const { peak, available } = await page.evaluate(async () => {
      const config = await import(new URL("config.js", location).href);
      const { files } = await import(new URL("files.js", location).href);
      const text = document.querySelector("#editor").value;
      const planned = config.plan(text, await files.all(config.modelFiles(text)));
      const info = await (await fetch("/api/info")).json();
      return { peak: planned.memory.run.peak, available: info.available };
    });
    assert.ok(peak > 0 && available > peak, `peak ${peak}, available ${available}`);
    assert.equal(await page.getAttribute("#memory", "data-over"), "false");
    assert.equal(await page.getAttribute("#memory", "data-error"), "false");
  }),
);

test("on a dark page the server's values are drawn in the dark map, the model under them asked once", SLOW, () => {
  const asked = [];
  return withPage(
    "server-dark",
    {
      context: { colorScheme: "dark" },
      prepare: async (page) => {
        page.on("request", (r) => asked.push(new URL(r.url())));
      },
    },
    async (page) => {
      await lib.waitReady(page);
      // A run long enough to pause by hand: the example's 534 steps are over in seconds on the
      // server, unpaced, and a Pause that came after them would run it again.
      let mark = await lib.statusMark(page);
      await lib.applyConfig(page, long);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await page.click("#tab-run");
      mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStep(page, 50);
      await page.click("#run");
      await lib.waitStatus(page, "Paused", { since: mark });
      // What was asked of that run, which Run made.
      const { id } = await newest();
      const ofRun = asked.filter((u) => u.pathname.startsWith(`/api/runs/${id}/`));
      // Values, not pictures: the page colours them, in its scheme's map.
      const values = ofRun.filter((u) => /\/(section|gather)$/.test(u.pathname));
      assert.ok(values.length > 0, "no values asked for");
      assert.deepEqual([...new Set(values.map((u) => u.searchParams.get("format")))], ["f32"]);
      assert.deepEqual([...new Set(values.map((u) => u.searchParams.get("map")))], [null]);
      // The model under the one plane shown, once for the run.
      assert.equal(ofRun.filter((u) => /\/underlay$/.test(u.pathname)).length, 1);
      // The traces, after the first time, only from where they were.
      const gathers = values.filter((u) => /\/gather$/.test(u.pathname)).map((u) => Number(u.searchParams.get("from")));
      assert.ok(gathers.some((from) => from > 0), `the traces were fetched whole each time: ${gathers}`);
      assert.equal(await page.getAttribute("#legend-bar", "data-map"), "dark");
      const luminance = await lib.meanLuminance(page, "#section");
      assert.ok(luminance < 0.35, `the section's mean luminance is ${luminance.toFixed(2)}`);
    },
  );
});

test("in 3D the server sends the three slices through the source, the model under each once", SLOW, () => {
  const asked = [];
  return withPage(
    "server-box",
    {
      prepare: async (page) => {
        page.on("request", (r) => asked.push(new URL(r.url())));
      },
    },
    async (page) => {
      await lib.waitReady(page);
      let mark = await lib.statusMark(page);
      await lib.applyConfig(page, tiny);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await page.click("#tab-run");
      await page.click('label:has(> input[name="plane"][value="3d"])');
      await lib.waitUntil(page, "the 3D view", () => / on slices through /.test(document.querySelector("#section-title").textContent));
      mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStatus(page, "Done", { since: mark });
      // tiny.toml's source is at node (20, 20, 10): the slices through it, as values.
      const since3d = asked.slice(asked.findIndex((u) => /\/section$/.test(u.pathname) && u.searchParams.get("plane") === "yz"));
      const sections = since3d.filter((u) => /\/section$/.test(u.pathname));
      const planes = new Set(sections.map((u) => `${u.searchParams.get("plane")} ${u.searchParams.get("index")} ${u.searchParams.get("format")}`));
      assert.deepEqual([...planes].sort(), ["xy 10 f32", "xz 20 f32", "yz 20 f32"]);
      // The models under them once each, at most: xz 20 was the plane on the screen before,
      // if a frame of it came before the switch.
      const models = since3d.filter((u) => /\/underlay$/.test(u.pathname)).map((u) => `${u.searchParams.get("plane")} ${u.searchParams.get("index")}`);
      assert.deepEqual(
        models.filter((m) => m !== "xz 20").sort(),
        ["xy 10", "yz 20"],
      );
      assert.ok(models.filter((m) => m === "xz 20").length <= 1, `models asked for: ${models}`);
      assert.match(await page.textContent("#section-title"), /through x = 200 m, y = 200 m, depth 100 m$/);
    },
  );
});

test("in 3D the server sends |v| in the volume when the box shows it, and no slices when it shows it alone", SLOW, () => {
  const asked = [];
  return withPage(
    "server-volume",
    {
      prepare: async (page) => {
        page.on("request", (r) => asked.push(new URL(r.url())));
      },
    },
    async (page) => {
      await lib.waitReady(page);
      let mark = await lib.statusMark(page);
      await lib.applyConfig(page, tiny);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await page.click("#tab-run");
      await page.click('label:has(> input[name="plane"][value="3d"])');
      await page.click('label:has(> input[name="show"][value="both"])');
      mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStatus(page, "Done", { since: mark });
      await lib.waitUntil(page, "|v|'s scale", () => !document.querySelector("#volume-legend").hidden);
      const volumes = asked.filter((u) => /\/volume$/.test(u.pathname));
      assert.ok(volumes.length >= 1, "no volume asked for");
      assert.deepEqual([...new Set(volumes.map((u) => u.searchParams.get("blocks")))], [String(1 << 19)]);
      assert.ok(await page.isVisible("#section-legend"));
      // |v| alone: the volume, and no section.
      const from = asked.length;
      await page.click('label:has(> input[name="show"][value="volume"])');
      await lib.waitUntil(page, "the slices' scale gone", () => document.querySelector("#section-legend").hidden);
      const since = asked.slice(from).map((u) => u.pathname.split("/").at(-1));
      assert.ok(since.includes("volume"), `asked for ${since}`);
      assert.ok(!since.includes("section") && !since.includes("underlay"), `asked for ${since}`);
    },
  );
});

test("a run the server is running already isn't an error when the page asks to run it", SLOW, () =>
  // The browser reports a 409 the page may be answered with (the run done already); the page
  // itself shows nothing.
  withPage("server-409", { allow: /409/ }, async (page) => {
    await lib.waitReady(page);
    // The page's run is made by its first Run: paused at once, it is a paused run like any. A
    // run long enough to pause by hand: the example's is over in seconds on the server.
    let made = await lib.statusMark(page);
    await lib.applyConfig(page, long);
    await lib.waitStatus(page, "Ready to run", { since: made });
    await page.click("#tab-run");
    made = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: made });
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: made });
    const run = await newest();
    assert.equal(run.phase, "paused");
    // Someone else (another page, `vibe-rations remote`) runs it.
    assert.equal((await api("POST", `api/runs/${run.id}/resume`)).status, 200);
    // Resumed again, it is left running (200), or it has ended already (409).
    const again = await api("POST", `api/runs/${run.id}/resume`);
    const running = again.status === 200 && again.body.phase === "running";
    assert.ok(running || (again.status === 409 && again.body.error.includes("done")), JSON.stringify(again));
    const mark = await lib.statusMark(page);
    await page.click("#run");
    // Running, or done already: the page follows it either way, and on while it runs.
    await lib.waitStatus(page, running ? "Running" : "Done", { since: mark });
    assert.equal(await page.textContent("#run"), running ? "Pause" : "Run again");
    if (running) {
      const [before] = await lib.steps(page);
      await lib.waitStep(page, before + 10);
      // Paused, it leaves the machine to the tests after it.
      assert.equal((await api("POST", `api/runs/${run.id}/pause`)).status, 200);
    }
  }),
);

/// A connection to the run that can be cut, as a tunnel drops, and mended: its requests are
/// routed from before the page loads, and fail while it is cut. Routing them only while it
/// was cut took requests on their way as `page.unroute` stopped the routing, and the page
/// waited for one of them at "Reconnecting…" for a minute (four times in CI, 2026-12): the
/// page gives a request up after its patience now (remote.js's PATIENCE_MS), but a test of
/// a lost connection mustn't lose one of its own.
function cuttable() {
  const line = { down: false };
  line.prepare = (page) => page.route(/\/api\/runs\//, (route) => (line.down ? route.abort() : route.continue()));
  return line;
}

test("following a run through a lost connection says Reconnecting… and carries on", SLOW, () => {
  const line = cuttable();
  return withPage("server-reconnecting", { allow: /ERR_FAILED/, prepare: line.prepare }, async (page) => {
    await lib.waitReady(page);
    // A run that runs on for as long as the test takes: the example's is over in seconds.
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, long);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    // Made by Run.
    const run = await newest();
    // The run's requests fail, as through a tunnel that dropped.
    line.down = true;
    mark = await lib.statusMark(page);
    await lib.waitStatus(page, "Reconnecting…", { since: mark });
    await lib.sleep(1500);
    line.down = false;
    await lib.waitStatus(page, "Running", { since: mark });
    const [before] = await lib.steps(page);
    await lib.waitStep(page, before + 10);
    // Paused, it leaves the machine to the tests after it.
    assert.equal((await api("POST", `api/runs/${run.id}/pause`)).status, 200);
  });
});

test("a Pause pressed while the connection is down pauses the run once it is back", SLOW, () => {
  const line = cuttable();
  return withPage("server-pause-while-down", { allow: /ERR_FAILED/, prepare: line.prepare }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, long);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    // Made by Run.
    const run = await newest();
    line.down = true;
    mark = await lib.statusMark(page);
    await lib.waitStatus(page, "Reconnecting…", { since: mark });
    // Pause, while nothing reaches the server: the page waits for it, and says so.
    await page.click("#run");
    await lib.sleep(1500);
    assert.equal(await page.textContent("#status"), "Reconnecting…");
    mark = await lib.statusMark(page);
    line.down = false;
    await lib.waitStatus(page, "Paused", { since: mark });
    const paused = (await api("GET", `api/runs/${run.id}`)).body;
    assert.equal(paused.phase, "paused", "the server never heard the pause");
    assert.ok(paused.step < paused.total_steps);
    // And the page stays so: no error, no run carrying on behind it.
    await lib.sleep(1000);
    assert.equal(await page.textContent("#status"), "Paused");
    assert.equal(await page.textContent("#run"), "Resume");
    assert.equal((await api("GET", `api/runs/${run.id}`)).body.step, paused.step);
  });
});

test("a picture the server never answers is given up after a while, and following carries on", SLOW, () => {
  // One request that is neither answered nor refused, as through a tunnel that died between
  // two requests: frames go one after the other, so it held the page at the step it had
  // reached for good. The page gives it up (an abort, ERR_ABORTED) after PATIENCE_MS, 20 s.
  const held = [];
  let hold = false;
  const prepare = (page) =>
    page.route(/\/api\/runs\/[^/]+\/section/, (route) => {
      if (!hold) return route.continue();
      hold = false;
      held.push(route);
    });
  return withPage("server-unanswered", { prepare, allow: /ERR_ABORTED/ }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, longer);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    // Made by Run.
    const run = await newest();
    mark = await lib.statusMark(page);
    hold = true;
    await lib.waitStatus(page, "Reconnecting…", { since: mark, timeout: 40_000 });
    assert.equal(held.length, 1);
    await lib.waitStatus(page, "Running", { since: mark });
    const [before] = await lib.steps(page);
    await lib.waitStep(page, before + 10);
    assert.equal((await api("POST", `api/runs/${run.id}/pause`)).status, 200);
  });
});

test("a configuration applied while a status of the run before is on its way shows the new one, ready to run", SLOW, () =>
  withPage("server-apply-running", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, long);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    await lib.waitStep(page, 5);
    // The run's statuses arrive a second late: one is on its way when the new
    // configuration is applied, and says the run before is running.
    const status = /\/api\/runs\/[^/?]+$/;
    const late = async (route) => {
      try {
        const response = await route.fetch();
        await lib.sleep(1000);
        await route.fulfill({ response });
      } catch {} // the page closed meanwhile
    };
    await page.route(status, late);
    await lib.sleep(300);
    mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    await lib.sleep(1500);
    assert.equal(await page.textContent("#status"), "Ready to run");
    assert.equal(await page.textContent("#run"), "Run");
    assert.equal(await page.textContent("#stat-step"), "0 / 162");
    await page.unroute(status, late);
    // It runs.
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
  }),
);

/// Answers the page's /api/info as the server does, with `more(info)`'s fields in place of the
/// server's own: a machine, GPUs and runs it may not have.
const infoWith = (more) => (page) =>
  page.route(/\/api\/info$/, async (route) => {
    const response = await route.fetch();
    const info = await response.json();
    await route.fulfill({ response, json: { ...info, ...more(info) } });
  });

const GIB = 2 ** 30;
const card = (kind, name, memory, doubles = true) => ({ kind, name, memory, free: null, checked: null, doubles });
const ran = (kind, device, mcells_per_second, order, finished) => ({
  kind,
  device,
  mcells_per_second,
  wall_seconds: 10,
  forward_runs: 1,
  cell_updates: Math.round(mcells_per_second * 1e7),
  order,
  points: [101, 101, 67],
  threads: 64,
  kernels: "avx2",
  finished,
});

/// The Plan tab's choices and what it shows for them.
const planShows = (page) =>
  page.evaluate(() => {
    const select = document.querySelector("#plan-profile");
    const ctx = document.createElement("canvas").getContext("2d");
    ctx.font = getComputedStyle(select).font;
    return {
      profile: select.value,
      label: select.selectedOptions[0].text,
      title: select.selectedOptions[0].title,
      // The words against what the select shows of them, as plan.test.mjs measures them.
      over: ctx.measureText(select.selectedOptions[0].text).width - (select.clientWidth - 36),
      on: document.querySelector("#plan-time-on").textContent,
      work: document.querySelector("#plan-time-work").textContent,
      notes: [...document.querySelectorAll("#plan-time-notes li")].map((li) => li.textContent),
      gpuBar: document.querySelector('#plan-memory-bars [data-place="gpu"] .bar-what')?.textContent ?? null,
      gpuLimit: document.querySelector('#plan-memory-bars [data-place="gpu"] .bar-amount')?.textContent ?? null,
      machineBar: Boolean(document.querySelector('#plan-memory-bars [data-place="machine"]')),
    };
  });

test("the Plan tab times the run server on its own machine: its CPU and GPUs, by the runs it finished", SLOW, () =>
  withPage(
    "server-own-machine",
    {
      // A window whose select is the narrowest (288 px), where a long CPU's name is cut.
      viewport: { width: 1000, height: 900 },
      prepare: infoWith((info) => ({
        machine: { ...info.machine, cpu: "AMD Ryzen Threadripper PRO 7995WX 96-Cores", cores: 96, threads: 192 },
        gpus: [card("cuda", "NVIDIA GeForce GTX 1080", 8 * GIB), card("opencl", "NVIDIA GeForce GTX 1080", 8 * GIB), card("opencl", "AMD Radeon RX 7900 XTX", 24 * GIB)],
        gpu_search: { finished: true, cuda: "gpus", opencl: "gpus" },
        // Newest first: two forward runs at order 8 on the CPU, one before at order 4.
        speeds: [ran("run", "cpu", 120, 8, 1796000300), ran("run", "cpu", 100, 8, 1796000200), ran("run", "cpu", 210, 4, 1796000100)],
      })),
    },
    async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-plan");
      await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
      assert.equal(await page.inputValue("#plan-target"), "server");
      await page.selectOption("#plan-gpu", "none");
      let shows = await planShows(page);
      // Its CPU, named short and cut to fit, whole in its title.
      assert.equal(shows.profile, "this-server");
      assert.equal(shows.title, "Run server, Ryzen Threadripper PRO 7995WX");
      assert.match(shows.label, /^Run server, Ryzen Thr.*…$/);
      assert.ok(shows.over <= 0, `${shows.label}: ${shows.over} px over`);
      // Timed by its runs at the newest's order, the slowest to the fastest.
      assert.match(shows.work, / at 100–120 Mcell\/s,/);
      assert.ok(shows.notes.includes("measured on the run server: 2 forward runs at order 8, 100–120 Mcell/s"), JSON.stringify(shows.notes));
      // Its memory is the server's bar, not a second one.
      assert.equal(shows.machineBar, false);
      assert.equal(shows.gpuBar, "The server's GPU (8 GiB)");
      // Each GPU it has once, timed as the nearest profile is until a run finishes on it.
      const options = await page.$$eval("#plan-profile option", (all) => all.map((o) => [o.value, o.title]));
      assert.deepEqual(
        options.filter(([id]) => id.startsWith("this-server")),
        [
          ["this-server", "Run server, Ryzen Threadripper PRO 7995WX"],
          ["this-server-gpu-0", "Run server, GTX 1080 (not timed)"],
          ["this-server-gpu-1", "Run server, Radeon RX 7900 XTX (not timed)"],
        ],
      );
      // `--gpu` takes CUDA's first; `--gpu=opencl` the first OpenCL lists.
      for (const [gpu, id] of [["auto", "this-server-gpu-0"], ["cuda", "this-server-gpu-0"], ["opencl", "this-server-gpu-0"]]) {
        await page.selectOption("#plan-gpu", gpu);
        assert.equal(await page.inputValue("#plan-profile"), id, gpu);
      }
      await page.selectOption("#plan-profile", "this-server-gpu-1");
      shows = await planShows(page);
      assert.equal(shows.gpuBar, "The server's GPU (24 GiB)");
      assert.match(shows.gpuLimit, / of 24 GiB$/);
      assert.ok(
        shows.notes.some((n) => /^a guess: no 3D run has finished on the run server's GPU yet, so it is timed as the Consumer GPU \(GTX 1080, 8 GiB\) is \(\d+–\d+ Mcell\/s at order 8\)$/.test(n)),
        JSON.stringify(shows.notes),
      );
      // A gradient's time from forward runs, until a gradient has finished there.
      await page.selectOption("#plan-gpu", "none");
      await page.selectOption("#plan-mode", "gradient");
      shows = await planShows(page);
      assert.equal(shows.profile, "this-server");
      assert.ok(shows.notes.some((n) => n.startsWith("measured on the run server: 2 finished runs at order 8 (none a gradient yet)")), JSON.stringify(shows.notes));
      // The server's names fit the select, cut or not. (Not every built-in name does in a
      // window this wide: three are 1–14 px over in CI's font, AGENTS.md says which.)
      for (const id of await page.$$eval("#plan-profile option", (all) => all.map((o) => o.value).filter((v) => v.startsWith("this-server")))) {
        await page.selectOption("#plan-profile", id);
        const { label, over } = await planShows(page);
        assert.ok(over <= 0, `${label}: ${over} px over`);
      }
    },
  ),
);

test("a run server without a GPU offers none, and plans no GPU's memory", SLOW, () =>
  withPage(
    "server-no-gpu",
    {
      prepare: infoWith(() => ({ gpus: [], gpu_search: { finished: true, cuda: "no_driver", opencl: "no_gpu" }, speeds: [] })),
    },
    async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-plan");
      await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
      const gpus = await page.$$eval("#plan-gpu option", (all) => all.map((o) => [o.value, o.disabled, o.title]));
      assert.deepEqual(gpus, [
        ["none", false, ""],
        ["auto", true, "The run server has no GPU"],
        ["cuda", true, "The run server has no GPU that CUDA lists"],
        ["opencl", true, "The run server has no GPU that OpenCL lists"],
      ]);
      const shows = await planShows(page);
      assert.equal(shows.profile, "this-server");
      assert.match(shows.label, /\(not timed\)$/);
      assert.ok(shows.notes.some((n) => /^a guess: no 3D run has finished on the run server's CPU yet, so it is timed as the .+ is \(\d+–\d+ Mcell\/s at order 8\)$/.test(n)), JSON.stringify(shows.notes));
      assert.equal(shows.gpuBar, null);
      // Elsewhere every GPU is offered again.
      await page.selectOption("#plan-target", "ssh");
      assert.deepEqual(await page.$$eval("#plan-gpu option", (all) => all.filter((o) => o.disabled).length), 0);
    },
  ),
);

test("a run or inversion that finishes on the server times the Plan tab's server at once", SLOW, async () => {
  // Runs other tests left running are paused: an inversion stepping beside one shares the
  // CPU, and the server keeps no speed of it ("shared").
  for (const run of (await api("GET", "api/runs")).body) {
    // One that finished meanwhile answers 409.
    if (run.phase === "running") assert.match(String((await api("POST", `api/runs/${run.id}/pause`)).status), /^(200|409)$/);
  }
  // Runs other tests finished are left out of what the server says, so that the server is
  // untimed until this test's own run finishes.
  const since = Math.floor(Date.now() / 1000);
  const notes = (re) => [...document.querySelectorAll("#plan-time-notes li")].some((li) => new RegExp(re).test(li.textContent));
  return withPage(
    "server-timed-by-its-runs",
    {
      query: "?example=sphere-inversion",
      prepare: infoWith((info) => ({ speeds: info.speeds.filter((s) => s.finished >= since) })),
    },
    async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-plan");
      await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
      await page.selectOption("#plan-gpu", "none");
      let shows = await planShows(page);
      assert.equal(shows.profile, "this-server");
      assert.match(shows.label, /\(not timed\)$/);
      // Run to the end, the Plan tab out of sight.
      await page.click("#tab-run");
      let mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStatus(page, "Done", { since: mark });
      await page.click("#tab-plan");
      await lib.waitUntil(page, "the server timed by the run", notes, "^measured on the run server: 1 forward run at order 8, ");
      shows = await planShows(page);
      assert.doesNotMatch(shows.label, /\(not timed\)/);
      // An inversion's time: by the forward run, until an inversion has finished there.
      await page.selectOption("#plan-mode", "invert");
      await lib.waitUntil(page, "the inversion timed by the run", notes, "^measured on the run server: 1 finished run at order 8 \\(none an inversion yet\\), ");
      // One iteration (a gradient alone would show the gradient, asked for before there is one).
      await page.click("#tab-fwi");
      await page.fill('[data-inversion="iterations"]', "1");
      await page.press('[data-inversion="iterations"]', "Tab");
      mark = await lib.statusMark(page);
      await page.click("#fwi-run");
      await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 120_000 });
      await page.click("#tab-plan");
      await lib.waitUntil(page, "the inversion timed by the inversion", notes, "^measured on the run server: 1 inversion at order 8, ");
    },
  );
});

test("the FWI tab's gradient on the server asks for no picture of it before there is one", SLOW, () =>
  withPage("server-gradient", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-fwi");
    const mark = await lib.statusMark(page);
    // While the observed traces are made and the gradient computed, the picture it shows (the
    // gradient's) has nothing to draw: said in words, not a 400 from the server, which the
    // harness counts as an error.
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inversion done", { since: mark });
    await lib.waitUntil(page, "a picture of the gradient", () => /^vs: −gradient/.test(document.querySelector("#inversion-title").textContent));
    // A parameter not inverted has no gradient at all.
    await page.click('label:has(input[name="fwi-parameter"][value="rho"])');
    await lib.waitUntil(page, "no gradient for ρ", () => document.querySelector("#fwi-picture-note").textContent === "there is no gradient for rho (yet)");
  }),
);
