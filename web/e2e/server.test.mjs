// The built page (web/dist) served by `vibe-rations serve` (target/release/vibe-rations, or
// VIBE_RATIONS_BIN), which hands it the server's solver (remote.js): runs named after the
// Plan tab's file, a run the server says is running already when the page asks to run it,
// a connection lost while following a run or pausing it, and a configuration applied while
// a status of the run before is on its way. Skipped, saying why, when the binary isn't built:
// `cargo build --release` first. `just web-e2e` runs it with the others.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { connect } from "node:net";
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

/// Gives the server's connection pool idle threads for a browser's burst of connections.
/// tiny_http (0.12) runs each connection, for as long as it stays open, on a pool that wakes
/// one idle thread per new connection; a thread woken but not yet run still counts as idle,
/// so a connection that arrives meanwhile is queued with a wake-up that reaches nobody, and
/// waits until some other connection closes: in these tests, the stalled page.goto's own
/// 60 s timeout. It needs no busy cores: a woken thread takes 0.05–0.6 ms to run here, longer
/// than the 10–40 µs between the page's new connections. A burst of connections to warm the
/// pool loses its wake-ups the same way and grew it by nothing in 7 of 50 probes (the only
/// stalls followed those), so they are opened one at a time, each once the one before is
/// answered: each finds every earlier thread busy and gets a new one (12 new in 50 of 50),
/// and closed, they wait 5 s before they go, more than the page's six connections use up.
/// The server needs the fix itself (another HTTP server, or a patched pool); see AGENTS.md.
async function warm() {
  const { port, hostname } = new URL(url);
  const sockets = [];
  for (let i = 0; i < 16; i++) {
    const socket = connect(Number(port), hostname);
    socket.on("error", () => {});
    await new Promise((resolve, reject) => {
      socket.once("data", resolve);
      socket.once("error", reject);
      socket.write(`GET /api/info HTTP/1.1\r\nHost: ${hostname}\r\n\r\n`);
    });
    sockets.push(socket);
  }
  for (const socket of sockets) socket.destroy();
  await lib.sleep(100);
}

/// Opens the page on the server with the 3D explosion example, which runs there for a while: the
/// 2D one the page starts with is over in a moment on a server, which keeps no pace.
const withPage = (name, options, check) =>
  lib.withPage(browser, url, name, { prepare: warm, query: "?example=explosion", ...options }, check);

/// The server's API, from here.
const api = async (method, path) => {
  const response = await fetch(new URL(path, url), { method });
  return { status: response.status, body: await response.json() };
};

/// The newest run on the server.
const newest = async () => (await api("GET", "api/runs")).body[0];

test("served by vibe-rations serve, the page runs on the server, the run named after its file", SLOW, () =>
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
    const run = await newest();
    assert.equal(run.name, "named.toml");
    assert.equal(run.phase, "paused");
    await page.click("#tab-run");
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    assert.equal((await api("GET", `api/runs/${run.id}`)).body.phase, "done");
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
        await warm();
        page.on("request", (r) => asked.push(new URL(r.url())));
      },
    },
    async (page) => {
      await lib.waitReady(page);
      const mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStep(page, 50);
      await page.click("#run");
      await lib.waitStatus(page, "Paused", { since: mark });
      // Values, not pictures: the page colours them, in its scheme's map.
      const values = asked.filter((u) => /\/(section|gather)$/.test(u.pathname));
      assert.ok(values.length > 0, "no values asked for");
      assert.deepEqual([...new Set(values.map((u) => u.searchParams.get("format")))], ["f32"]);
      assert.deepEqual([...new Set(values.map((u) => u.searchParams.get("map")))], [null]);
      // The model under the one plane shown, once for the run.
      assert.equal(asked.filter((u) => /\/underlay$/.test(u.pathname)).length, 1);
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
        await warm();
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
        await warm();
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
    // Running, or done already: the page follows it either way.
    await lib.waitStatus(page, "Done", { since: mark });
    assert.equal(await page.textContent("#run"), "Run again");
  }),
);

test("following a run through a lost connection says Reconnecting… and carries on", SLOW, () =>
  withPage("server-reconnecting", { allow: /ERR_FAILED/ }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    // The run's requests fail, as through a tunnel that dropped.
    const cut = (route) => route.abort();
    await page.route(/\/api\/runs\//, cut);
    mark = await lib.statusMark(page);
    await lib.waitStatus(page, "Reconnecting…", { since: mark });
    await lib.sleep(1500);
    await page.unroute(/\/api\/runs\//, cut);
    await lib.waitStatus(page, "Done", { since: mark });
    const [step, total] = await lib.steps(page);
    assert.equal(step, total);
  }),
);

test("a Pause pressed while the connection is down pauses the run once it is back", SLOW, () =>
  withPage("server-pause-while-down", { allow: /ERR_FAILED/ }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, long);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    const run = await newest();
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    const cut = (route) => route.abort();
    await page.route(/\/api\/runs\//, cut);
    mark = await lib.statusMark(page);
    await lib.waitStatus(page, "Reconnecting…", { since: mark });
    // Pause, while nothing reaches the server: the page waits for it, and says so.
    await page.click("#run");
    await lib.sleep(1500);
    assert.equal(await page.textContent("#status"), "Reconnecting…");
    mark = await lib.statusMark(page);
    await page.unroute(/\/api\/runs\//, cut);
    await lib.waitStatus(page, "Paused", { since: mark });
    const paused = (await api("GET", `api/runs/${run.id}`)).body;
    assert.equal(paused.phase, "paused", "the server never heard the pause");
    assert.ok(paused.step < paused.total_steps);
    // And the page stays so: no error, no run carrying on behind it.
    await lib.sleep(1000);
    assert.equal(await page.textContent("#status"), "Paused");
    assert.equal(await page.textContent("#run"), "Resume");
    assert.equal((await api("GET", `api/runs/${run.id}`)).body.step, paused.step);
  }),
);

test("a configuration applied while a status of the run before is on its way sets up the new run, paused", SLOW, () =>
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
