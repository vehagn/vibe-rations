// What a page `vibe-rations serve` serves shows before Run, against a server of its own
// (target/release/vibe-rations, or VIBE_RATIONS_BIN; docs/notes/server.md, "The page's runs on
// the server"): nothing set up there until Run, whatever the visitor looks at (G1); the picture,
// the info and the traces a paused run of the same text shows, pixel for pixel and byte for
// byte (G2); and what only the server can refuse said at Run, what the set-up refuses said at
// load, with nothing left there (G4). Skipped, saying why, when the binary isn't built:
// `cargo build --release` first.

import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
const explosion = await readFile(new URL("../../examples/explosion.toml", import.meta.url), "utf8");

let browser, server, data, url;

before(async () => {
  if (missing) return;
  data = mkdtempSync(join(tmpdir(), "vibe-rations-before-run-"));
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

/// The server's API, from here: the status and the body, as JSON.
async function api(method, path, body = undefined) {
  const response = await fetch(new URL(path, url), { method, body });
  return { status: response.status, body: await response.json() };
}

/// The runs on the server, as [name, phase, started].
const runs = async () => (await api("GET", "api/runs")).body.map((r) => [r.name, r.phase, r.started]);

/// The server's resident memory in MiB, where the system says (Linux's /proc), else null.
function serverMiB() {
  try {
    return Number(readFileSync(`/proc/${server.pid}/status`, "utf8").match(/^VmRSS:\s+(\d+) kB$/m)[1]) / 1024;
  } catch {
    return null;
  }
}

/// Every request the page makes under /api/, as "METHOD /path?query", in `into`.
const recording = (into) => (page) =>
  page.on("request", (r) => {
    const u = new URL(r.url());
    if (u.pathname.startsWith("/api/")) into.push(`${r.method()} ${u.pathname}${u.search}`);
  });

/// An .npy file of float32 values, shape `shape`, the value at flat index i `value(i)`.
function npy(shape, value) {
  let header = `{'descr': '<f4', 'fortran_order': False, 'shape': (${shape.join(", ")}), }`;
  header += `${" ".repeat(63 - ((10 + header.length) % 64))}\n`;
  const count = shape.reduce((a, b) => a * b, 1);
  const bytes = Buffer.alloc(10 + header.length + 4 * count);
  bytes.write("\x93NUMPY", 0, "latin1");
  bytes.writeUInt8(1, 6);
  bytes.writeUInt16LE(header.length, 8);
  bytes.write(header, 10, "latin1");
  for (let i = 0; i < count; i++) bytes.writeFloatLE(value(i), 10 + header.length + 4 * i);
  return bytes;
}

/// The section's pixels, hashed, with its size: two pictures that differ anywhere differ here.
const picture = (page) =>
  page.$eval("#section", (canvas) => {
    const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
    let hash = 2166136261;
    for (let i = 0; i < data.length; i++) hash = Math.imul(hash ^ data[i], 16777619);
    return `${canvas.width} × ${canvas.height}, ${hash >>> 0}`;
  });

/// The picture once it has stopped changing: the same two looks 200 ms apart.
async function settled(page) {
  const end = Date.now() + lib.TIMEOUT;
  let last = await picture(page);
  for (;;) {
    await lib.sleep(200);
    const now = await picture(page);
    if (now === last) return now;
    if (Date.now() > end) throw new Error(`the picture kept changing for ${lib.TIMEOUT} ms`);
    last = now;
  }
}

/// The picture once it is `want`, or as it is after 10 s.
async function becomes(page, want) {
  const end = Date.now() + 10_000;
  let now;
  while ((now = await picture(page)) !== want && Date.now() < end) await lib.sleep(100);
  return now;
}

/// What the page says around the picture: its info list, title, key and steps.
const words = (page) =>
  page.evaluate(() => ["#info", "#section-title", "#key", "#stat-step"].map((s) => document.querySelector(s).textContent));

/// Shows `what` ("model", "both", "wavefield": the Picture; "3d", "xz"…: the plane).
async function show(page, what) {
  const name = ["model", "both", "wavefield"].includes(what) ? "picture" : "plane";
  await page.click(`label:has(> input[name="${name}"][value="${what}"])`);
}

/// The traces the page downloads (Traces (.npy)).
async function traces(page) {
  const [file] = await Promise.all([page.waitForEvent("download"), page.click("#download-traces")]);
  return readFileSync(await file.path());
}

test("before Run the page sets nothing up on the server, whatever is looked at; Run makes the run, once", SLOW, async (t) => {
  const asked = [];
  // A model of the visitor's own, from files: a layer over a faster one that dips along x.
  const [nx, ny, nz] = [31, 25, 21];
  const deep = (i) => {
    const x = i % nx;
    const z = Math.floor(i / (nx * ny));
    return z > 8 + x / 6;
  };
  const opened = [
    "[grid]\npoints = [31, 25, 21]\nspacing = 10.0\n[time]\nduration = 0.15",
    "[boundary]\npml_width = 6\nfree_surface = true",
    '[model.files]\nvp = "mine/vp.npy"\nvs = "mine/vs.npy"\nrho = "mine/rho.npy"',
    '[[source]]\nposition = [150.0, 120.0, 60.0]\nexplosion = 1e12\nwavelet = { kind = "ricker", frequency = 15.0 }',
    '[receivers]\ncomponents = ["vz"]\n[[receivers.line]]\nfrom = [60.0, 120.0, 0.0]\nto = [240.0, 120.0, 0.0]\ncount = 10',
  ].join("\n");
  const shape = [nz, ny, nx];
  const files = [
    ["vp.npy", npy(shape, (i) => (deep(i) ? 3200 : 2000))],
    ["vs.npy", npy(shape, (i) => (deep(i) ? 1800 : 1100))],
    ["rho.npy", npy(shape, (i) => (deep(i) ? 2400 : 2000))],
  ];
  const examples = await (await fetch(new URL("examples/index.json", url))).json();
  let made;
  await lib.withPage(browser, url, "before-run-nothing", { query: "?example=explosion-2d", prepare: recording(asked) }, async (page) => {
    await lib.waitReady(page);
    // The FWI tab, which asks the server what an inversion would need (POST /api/estimate,
    // which keeps nothing), and the Plan tab.
    await page.click("#tab-fwi");
    await lib.waitUntil(page, "the inversion's memory", () => !document.querySelector("#fwi-memory").hidden);
    assert.ok(asked.some((a) => a.startsWith("POST /api/estimate")), asked.join(", "));
    await page.click("#tab-plan");
    await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
    await page.click("#tab-run");
    // Every example, Marmousi2's with the model files beside them.
    for (const example of examples) {
      const mark = await lib.statusMark(page);
      await page.selectOption("#example", example);
      await lib.waitStatus(page, "Ready to run", { since: mark });
    }
    // A configuration applied.
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    // One opened with its model files, which Run sends.
    mark = await lib.statusMark(page);
    await page.setInputFiles("#open-files", [
      ...files.map(([name, buffer]) => ({ name, mimeType: "application/octet-stream", buffer })),
      { name: "mine.toml", mimeType: "text/plain", buffer: Buffer.from(opened) },
    ]);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.equal(await page.inputValue("#example"), "opened:mine.toml");
    // The 3D box, its slices and |v| in the volume.
    await page.click("#tab-run");
    await show(page, "3d");
    await page.click('label:has(> input[name="show"][value="both"])');
    await lib.waitUntil(page, "the 3D view", () => / on slices through /.test(document.querySelector("#section-title").textContent));
    await settled(page);
    // The page hidden and brought back (headless Chromium keeps no page in its back-forward
    // cache, so it is told).
    await page.evaluate(() => dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true })));
    await page.evaluate(() => dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
    await lib.sleep(500);
    assert.equal(await page.textContent("#status"), "Ready to run");

    // Asked of the server: what it is, its runs, an inversion's memory; never a run.
    const allowed = /^(GET \/api\/info|GET \/api\/runs|POST \/api\/estimate(\?kind=\w+)?)$/;
    assert.deepEqual(asked.filter((a) => !allowed.test(a)), [], "asked before Run");
    assert.deepEqual(await runs(), []);
    // Its memory where the page before B3 left a run set up for each configuration it
    // showed: 9–679 MiB an example, loh3's the most (the research log's B3 entry, measured
    // in headless Chromium against a server).
    const mib = serverMiB();
    if (mib !== null) {
      t.diagnostic(`the server's resident memory before Run: ${mib.toFixed(1)} MiB`);
      assert.ok(mib < 32, `the server holds ${mib.toFixed(1)} MiB before Run`);
    }

    // Run: the run made, its files sent, started, not paused, once.
    const from = asked.length;
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    // The request that makes the run with a key of its own, for a try again to find it by.
    const run = asked.slice(from).filter((a) => !a.startsWith("GET ")).map((a) => a.replace(/&key=[0-9a-f]{32}$/, "&key=…"));
    [made] = (await api("GET", "api/runs")).body;
    const of = `/api/runs/${made.id}`;
    assert.deepEqual(run, [
      "POST /api/runs?name=mine.toml&key=…",
      ...files.map(([name]) => `PUT ${of}/files/mine/${name}`),
      `POST ${of}/start`,
    ]);
    assert.deepEqual(await runs(), [["mine.toml", "done", true]]);
  });
  // Gone, for the tests after this, once the page that lists its outputs has gone.
  assert.equal((await api("DELETE", `api/runs/${made.id}`)).status, 200);
});

/// A small run from model files, whose first file the page's request for nobody answers (a
/// tunnel that died with it on its way, or a slow line): `prepare` routes the files' requests
/// into `held`, `open` opens the configuration and its files and waits for it to be shown,
/// and `allow` is the failed request a file given up makes (no console error comes of it).
function heldRun() {
  const held = [];
  const prepare = (page) => page.route(/\/api\/runs\/[^/]+\/files\//, (route) => held.push(route));
  const shape = [11, 1, 21];
  const opened = [
    "[grid]\npoints = [21, 1, 11]\nspacing = 10.0\n[time]\nduration = 0.05",
    "[boundary]\npml_width = 4",
    '[model.files]\nvp = "held/vp.npy"\nvs = "held/vs.npy"\nrho = "held/rho.npy"',
    '[[source]]\nposition = [100.0, 0.0, 50.0]\nexplosion = 1e12\nwavelet = { kind = "ricker", frequency = 25.0 }',
    '[receivers]\ncomponents = ["vz"]\n[[receivers.line]]\nfrom = [60.0, 0.0, 0.0]\nto = [140.0, 0.0, 0.0]\ncount = 5',
  ].join("\n");
  const open = async (page) => {
    const mark = await lib.statusMark(page);
    await page.setInputFiles("#open-files", [
      ...[2000, 1100, 2000].map((v, i) => ({ name: `${["vp", "vs", "rho"][i]}.npy`, mimeType: "application/octet-stream", buffer: npy(shape, () => v) })),
      { name: "held.toml", mimeType: "text/plain", buffer: Buffer.from(opened) },
    ]);
    await lib.waitStatus(page, "Ready to run", { since: mark });
  };
  const allow = /^request failed: PUT \S+\/files\/held\/vp\.npy net::ERR_ABORTED$/;
  return { held, prepare, open, allow };
}

test("Pause while Run's model file is on its way calls Run off at once: the file given up, nothing left or logged, the next Run made", SLOW, async () => {
  const { held, prepare, open, allow } = heldRun();
  let made;
  await lib.withPage(browser, url, "run-called-off", { query: "?example=explosion-2d", prepare, allow }, async (page) => {
    await lib.waitReady(page);
    await open(page);
    await page.click("#run");
    for (const end = Date.now() + 10_000; !held.length; await lib.sleep(20)) assert.ok(Date.now() < end, "Run sent no model file");
    // While Run makes its run, its button pauses, and says so, as the run bar's does.
    const labels = () => Promise.all([page.textContent("#run"), page.getAttribute("#run-bar-play", "aria-label"), page.getAttribute("#run-bar", "data-show")]);
    assert.deepEqual(await labels(), ["Pause", "Pause", "pause"]);
    let mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 5000 });
    assert.deepEqual([await page.textContent("#run"), await page.isEnabled("#run")], ["Run", true]);
    await lib.sleep(300);
    assert.deepEqual(await runs(), []);
    // Another configuration runs at once.
    mark = await lib.statusMark(page);
    await page.selectOption("#example", "explosion-2d.toml");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    [made] = (await api("GET", "api/runs")).body;
    assert.deepEqual(await runs(), [["explosion-2d.toml", "done", true]]);
  });
  assert.equal((await api("DELETE", `api/runs/${made.id}`)).status, 200);
});

test("Run whose request to make its run lost its answer makes one run, found again by its key", SLOW, async () => {
  // The first request reaches the server, which makes the run, and its answer is lost on the
  // way back, as through a connection that dropped.
  let lost = 0;
  const prepare = (page) =>
    page.route(/\/api\/runs\?name=/, async (route) => {
      if (lost++) return route.continue();
      await route.fetch();
      await route.abort("connectionreset");
    });
  // The lost answer, as the browser reports it: the request failed, and in the console.
  const allow = /^(request failed: POST \S+|page console: Failed to load resource: net::ERR_CONNECTION_RESET \(\S+)\/api\/runs\?name=explosion-2d\.toml&key=[0-9a-f]{32}( net::ERR_CONNECTION_RESET|\))$/;
  let made;
  await lib.withPage(browser, url, "run-answer-lost", { query: "?example=explosion-2d", prepare, allow }, async (page) => {
    await lib.waitReady(page);
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    assert.equal(lost, 2, "the request that makes the run was sent once more");
    const statuses = await page.evaluate((from) => window.__statuses.slice(from), mark);
    assert.ok(statuses.includes("Reconnecting…"), statuses.join(", "));
    assert.deepEqual(await runs(), [["explosion-2d.toml", "done", true]]);
    [made] = (await api("GET", "api/runs")).body;
  });
  assert.equal((await api("DELETE", `api/runs/${made.id}`)).status, 200);
});

test("what the status line says while Run makes its run keeps off the page's name on a phone", SLOW, async () => {
  for (const width of [320, 360, 412, 1280]) {
    const { held, prepare, open, allow } = heldRun();
    await lib.withPage(browser, url, `run-words-${width}`, { viewport: { width, height: 800 }, query: "?example=explosion-2d", prepare, allow }, async (page) => {
      await lib.waitReady(page);
      // CI's font, wider than most.
      await page.addStyleTag({ content: ':root, :root[data-theme] { --font: "DejaVu Sans" !important; }' });
      await open(page);
      // Each status as it is laid out: where its box begins, and where the name's letters end
      // and the column's gap after them.
      await page.evaluate(() => {
        window.__laidOut = [];
        const status = document.querySelector("#status");
        const name = document.createRange();
        name.selectNodeContents(document.querySelector(".brand h1"));
        new MutationObserver(() =>
          window.__laidOut.push({
            text: status.textContent,
            left: status.getBoundingClientRect().left,
            name: name.getBoundingClientRect().right + parseFloat(getComputedStyle(document.querySelector("header")).columnGap),
          }),
        ).observe(status, { childList: true, characterData: true, subtree: true });
      });
      await page.click("#run");
      for (const end = Date.now() + 10_000; !held.length; await lib.sleep(20)) assert.ok(Date.now() < end, "Run sent no model file");
      // The files' words come once they have taken a second.
      await lib.sleep(1500);
      const said = await page.evaluate(() => window.__laidOut);
      const mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 5000 });
      const words = said.map((s) => s.text);
      assert.equal(words[0], "Setting up", JSON.stringify(said));
      // Where the room is (412 px and up), each fits beside the name and the files are
      // named or counted. At 320 and 360 px no status fits beside the name in DejaVu Sans,
      // "Ready to run" and "Running" neither: there the page says "Setting up" alone, its
      // words before Run made the server's run.
      if (width >= 412) {
        for (const s of said) assert.ok(s.left >= s.name - 0.5, `"${s.text}" begins at ${s.left}, in the name's room (${s.name}) at ${width} px`);
        assert.match(words.at(-1), /^Sending .*1 of 3$/, JSON.stringify(words));
      } else {
        assert.deepEqual([...new Set(words)], ["Setting up"]);
      }
    });
    assert.deepEqual(await runs(), []);
  }
});

test("what the set-up refuses is said at load, what only the server can refuse at Run, and neither leaves a run", SLOW, (t) => {
  const asked = [];
  // A layer no rock could be (vs = vp), which a set-up refuses, and a grid of 1201 × 1201 × 801
  // nodes, a run of some 90 GiB, which the server hasn't the memory for (507).
  const unphysical = tiny.replace("vs = 1150.0", "vs = 2000.0");
  assert.notEqual(unphysical, tiny, "tiny.toml's vs isn't 1150");
  const huge = explosion.replace("points = [101, 101, 67]", "points = [1201, 1201, 801]");
  assert.notEqual(huge, explosion, "the explosion's grid isn't [101, 101, 67]");
  // The set-up's own words for the layer, from the command line.
  const where = mkdtempSync(join(tmpdir(), "vibe-rations-unphysical-"));
  let refused;
  try {
    writeFileSync(join(where, "unphysical.toml"), unphysical);
    execFileSync(BIN, ["check", join(where, "unphysical.toml")], { stdio: "pipe" });
  } catch (e) {
    refused = String(e.stderr).match(/setting up \S+: (.+)/)?.[1];
  } finally {
    rmSync(where, { recursive: true, force: true });
  }
  assert.match(refused ?? "", /^unphysical model at node /);
  return lib.withPage(browser, url, "before-run-refused", { query: "?example=explosion", allow: /\b507\b.*\/start\)?$/, expectError: true, prepare: recording(asked) }, async (page) => {
    await lib.waitReady(page);
    // Refused at load, in the set-up's words: Run can't be pressed, and nothing reaches the
    // server.
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, unphysical);
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    assert.ok((await page.textContent("#error")).includes(refused), `${await page.textContent("#error")} (the set-up: ${refused})`);
    await page.click("#tab-run");
    assert.equal(await page.isDisabled("#run"), true);
    assert.deepEqual(asked.filter((a) => !/^GET \/api\/(info|runs)$/.test(a)), []);
    assert.deepEqual(await runs(), []);

    const { body: info } = await api("GET", "api/info");
    if (info.available > 64 * 2 ** 30) return t.diagnostic(`the server has ${info.available} bytes available: no 507 to see`);
    mark = await lib.statusMark(page);
    await lib.applyConfig(page, huge);
    // (The error box showed the refusal before.)
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    // The memory line itself, not the status: it comes once the plan has.
    await lib.waitUntil(page, "the memory line", () => /more than the server has available/.test(document.querySelector("#memory-total").textContent));
    assert.equal(await page.getAttribute("#memory", "data-over"), "true");
    // Only the server can say what it has free at Run: Run is offered, and says.
    await page.click("#tab-run");
    assert.equal(await page.isEnabled("#run"), true);
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Not started", { since: mark, error: true });
    assert.match(await page.textContent("#error"), /^The run didn't start: the server hasn't the memory for it now \(.+\); finished runs it holds can be deleted from the list of runs/);
    assert.equal(await page.isEnabled("#run"), true);
    assert.deepEqual(await runs(), []);
  });
});

/// Makes `toml` a run on the server as the command line does, set up paused (`start?paused`):
/// what the page showed before Run was planned to be its first frame. Its id.
async function pausedRun(toml, name) {
  const { body: made } = await api("POST", `api/runs?name=${encodeURIComponent(name)}`, toml);
  assert.deepEqual(made.needs, [], `${name} names model files`);
  const { status, body } = await api("POST", `api/runs/${made.id}/start?paused=true`);
  assert.equal(status, 200, JSON.stringify(body));
  return made.id;
}

/// Attaches run `id` from the list of runs on `page`, and waits until it shows it.
async function attach(page, id) {
  // Looked at afresh: a list focused already isn't focused again.
  await page.$eval("#server-runs", (select) => select.blur());
  await page.focus("#server-runs");
  await lib.waitUntil(page, `run ${id} in the list`, (id) => [...document.querySelector("#server-runs").options].some((o) => o.value === id), id);
  const mark = await lib.statusMark(page);
  await page.selectOption("#server-runs", id);
  await lib.waitStatus(page, "Ready to run", { since: mark });
}

/// Pictures, info and traces of examples planned on a page, against a paused run of each one's
/// text set up by the server and attached in a second page, which opens another example so
/// that what it shows is the server's: each example's `looks` (Picture or plane) pixel for
/// pixel, its info, title and key word for word, and Traces (.npy) byte for byte. `options`
/// go to the pages (a phone's viewport and pixel ratio).
async function asPausedRuns(name, cases, options = {}) {
  const planned = [];
  await lib.withPage(browser, url, `${name}-planned`, { query: `?example=${cases[0].example}`, ...options }, async (page) => {
    await lib.waitReady(page);
    for (const { example, looks } of cases) {
      if ((await page.inputValue("#example")) !== `${example}.toml`) {
        const mark = await lib.statusMark(page);
        await page.selectOption("#example", `${example}.toml`);
        await lib.waitStatus(page, "Ready to run", { since: mark });
      }
      const seen = [];
      for (const look of looks) {
        await show(page, look);
        seen.push(await settled(page));
      }
      planned.push({ example, toml: await page.inputValue("#editor"), seen, words: await words(page), traces: await traces(page) });
    }
  });
  const ids = [];
  try {
    for (const p of planned) ids.push(await pausedRun(p.toml, `${p.example}.toml`));
    const asked = [];
    await lib.withPage(browser, url, `${name}-run`, { query: "?example=layered-2d", prepare: recording(asked), ...options }, async (page) => {
      await lib.waitReady(page);
      for (const [i, { example, seen, words: said, traces: npy }] of planned.entries()) {
        await attach(page, ids[i]);
        for (const [j, look] of cases[i].looks.entries()) {
          await show(page, look);
          assert.equal(await becomes(page, seen[j]), seen[j], `${example}, ${look}: the paused run's picture isn't the one planned`);
        }
        assert.deepEqual(await words(page), said, example);
        assert.ok((await traces(page)).equals(npy), `${example}: the traces differ`);
        // What it showed is the server's: the model under the plane came from there.
        assert.ok(asked.some((a) => a.startsWith(`GET /api/runs/${ids[i]}/underlay?`)), asked.join(", "));
      }
    });
  } finally {
    for (const id of ids) await api("DELETE", `api/runs/${id}`);
  }
}

test("the picture before Run is a paused run's first, with its info and traces: Model and Both in 2D, the 3D box", SLOW, () =>
  asPausedRuns("before-run-pictures", [
    { example: "explosion-2d", looks: ["model", "both"] },
    { example: "explosion", looks: ["wavefield", "3d"] },
  ]),
);

test("on a phone too, the picture before Run is a paused run's first", SLOW, () =>
  asPausedRuns(
    "before-run-phone",
    [
      { example: "explosion-2d", looks: ["both"] },
      { example: "loh1", looks: ["model"] },
    ],
    { viewport: { width: 412, height: 915 }, context: { deviceScaleFactor: 2.625, isMobile: true, hasTouch: true } },
  ),
);
