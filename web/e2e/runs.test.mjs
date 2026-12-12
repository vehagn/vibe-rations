// The page's runs on `vibe-rations serve` (target/release/vibe-rations, or VIBE_RATIONS_BIN)
// over their lives (decision D7): a run the page set up and never started goes with the page,
// and is set up again when the page is brought back or is asked to run it once the server has
// forgotten it or a restart has interrupted it; a started one, running or paused, outlives the
// page; the list of the server's runs says what each is, in words that fit it, and shows the
// one the page is on; a finished run attached from it shows what it has, its results only
// once the server has let its wavefield go, with its files to download, and is deleted once
// the visitor confirms. Each test file that serves the page has a server of its own (here
// one, others where a test stops and starts one again, and one that forgets quickly).
// Skipped, saying why, when the binary isn't built: `cargo build --release` first.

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

/// `vibe-rations serve` on `data` with `args` besides, listening on `listen` (any free port by
/// default): { url, stop() }.
async function serve(data, args = [], listen = "127.0.0.1:0") {
  const server = spawn(BIN, ["serve", "--listen", listen, "--data", data, "--page", process.env.WEB_DIST ?? DIST, ...args], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  // It says where it listens on stderr: "serving on http://127.0.0.1:<port>: …".
  const url = await new Promise((resolve, reject) => {
    const lines = createInterface({ input: server.stderr });
    lines.on("line", (line) => {
      const found = line.match(/serving on (http:\/\/[^\s:]+:\d+)/);
      if (found) resolve(`${found[1]}/`);
    });
    server.on("exit", (code) => reject(new Error(`vibe-rations serve exited (${code}) before it listened`)));
    server.on("error", reject);
  });
  const stopped = new Promise((resolve) => server.on("exit", resolve));
  return {
    url,
    stop: () => {
      server.kill();
      return stopped;
    },
  };
}

let browser, server, data;

before(async () => {
  if (missing) return;
  data = mkdtempSync(join(tmpdir(), "vibe-rations-runs-"));
  server = await serve(data);
  browser = await lib.playwright().chromium.launch();
});

after(async () => {
  await browser?.close();
  await server?.stop();
  if (data) rmSync(data, { recursive: true, force: true });
});

/// The server's API, from here: the status and the body, as JSON.
async function api(method, path, base = server.url, body = undefined) {
  const response = await fetch(new URL(path, base), { method, body });
  return { status: response.status, body: await response.json() };
}

/// The newest run on the server.
const newest = async (base = server.url) => (await api("GET", "api/runs", base)).body[0];

/// Runs `toml`, named `name`, on the server at `base` as the command line does, to its end:
/// its status then.
async function runToEnd(toml, name, base = server.url) {
  const { body: created } = await api("POST", `api/runs?name=${encodeURIComponent(name)}`, base, toml);
  assert.equal((await api("POST", `api/runs/${created.id}/start`, base)).status, 200);
  let s;
  await until(`${name} to end`, async () => (s = (await api("GET", `api/runs/${created.id}`, base)).body).phase === "done", 60_000);
  return s;
}

/// The options of the list of runs that don't fit it: each with the room it had. Measured in
/// the select's font against what the closed select shows of its text, found from pixels (a
/// row of blocks wider than it against none): its width less 36 px, its padding of 8 px each
/// side, 4 px more before the text and 16 for the arrow. (Less 28, the Plan tab's rule in
/// plan.test.mjs, let a name cut to it end with "· don".)
function unfitting() {
  const select = document.querySelector("#server-runs");
  const ctx = document.createElement("canvas").getContext("2d");
  ctx.font = getComputedStyle(select).font;
  const room = select.clientWidth - 36;
  return [...select.options].map((o) => [o.text, ctx.measureText(o.text).width]).filter(([, w]) => w > room).map(([t, w]) => `${t}: ${w.toFixed(0)} px in ${room}`);
}

/// Runs of every kind and phase, held or not by the server, with a long name, in words that
/// don't fit the list as it is drawn when cut as the page cuts them (`runLabel` in the room
/// `labelRuns` gives, its width less 40 px), each with its width: measured in the select's font
/// and in DejaVu Sans, CI's, wider than most.
async function unfittingAnyRun() {
  const { runLabel } = await import("/remote.js");
  const select = document.querySelector("#server-runs");
  const fonts = [getComputedStyle(select).font, '14px "DejaVu Sans"'];
  await Promise.all(fonts.map((font) => document.fonts.load(font)));
  const ctx = document.createElement("canvas").getContext("2d");
  const width = (text) =>
    Math.max(
      ...fonts.map((font) => {
        ctx.font = font;
        return ctx.measureText(text).width;
      }),
    );
  const room = select.clientWidth - 40;
  const unfit = [];
  for (const kind of ["run", "inversion"])
    for (const [phase, started] of [["created", false], ["paused", false], ["paused", true], ["running", true], ["done", true], ["failed", true], ["interrupted", false], ["interrupted", true]])
      for (const live of [true, false]) {
        const r = { name: "a-configuration-with-a-rather-long-name.toml", kind, phase, started, live, step: 99, total_steps: 100 };
        const label = runLabel(r, room, width);
        if (width(label) > room) unfit.push(`${label}: ${width(label).toFixed(0)} px in ${room}`);
      }
  return unfit;
}

/// The list of runs as it is once it has been looked at (focused, which lists them afresh)
/// and has `id` in it: [value, text] for each, and the value shown.
async function listed(page, id) {
  // Looked at afresh: a list focused already isn't focused again.
  await page.$eval("#server-runs", (select) => select.blur());
  await page.focus("#server-runs");
  await lib.waitUntil(page, `run ${id} in the list`, (id) => [...document.querySelector("#server-runs").options].some((o) => o.value === id), id);
  return page.$eval("#server-runs", (select) => ({ options: [...select.options].map((o) => [o.value, o.text]), shown: select.value }));
}

/// Waits until `check()` holds, or fails saying `what` after `ms`.
async function until(what, check, ms = 10_000) {
  const end = Date.now() + ms;
  while (!(await check())) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await lib.sleep(100);
  }
}

/// Opens the page on the server with the 3D explosion example, runs `check` on it with the
/// page's own context, and closes what is left; the page's unexpected errors fail the test.
/// `check` may close the page itself, as a visitor closes the tab.
async function onPage(name, { url = server.url, ...options }, check) {
  const { page, context, errors } = await lib.openPage(browser, url, { query: "?example=explosion", ...options });
  try {
    await check(page);
    if (!page.isClosed()) {
      assert.deepEqual(await lib.shownErrors(page), [], "the page showed an error");
      await lib.screenshot(page, name);
    }
  } catch (e) {
    if (!page.isClosed()) await lib.screenshot(page, `${name}-failed`).catch(() => {});
    if (errors.length) e.message += `\nunexpected errors: ${JSON.stringify(errors)}`;
    throw e;
  } finally {
    await context.close();
  }
  assert.deepEqual(errors, [], "unexpected errors");
}

test("a page closed with the run it set up never started leaves no run on the server", SLOW, () =>
  onPage("runs-close-unstarted", {}, async (page) => {
    await lib.waitReady(page);
    const run = await newest();
    assert.equal(run.phase, "paused");
    assert.equal(run.started, false);
    await page.close();
    // The page asked as it went: the server forgets such a run itself only after an hour.
    await until("the run to be forgotten", async () => (await api("GET", `api/runs/${run.id}`)).status === 404, 5000);
  }),
);

test("a page brought back from the back-forward cache sets up again the run that went as it left", SLOW, () => {
  // Pictures of the run that went, on their way as it went, find it gone.
  let gone = null;
  const allow = { test: (error) => gone !== null && / 404 /.test(error) && error.includes(`/api/runs/${gone}/`) };
  return onPage("runs-back", { allow }, async (page) => {
    await lib.waitReady(page);
    const run = await newest();
    gone = run.id;
    // Headless Chromium under Playwright keeps no page in its back-forward cache (going back
    // loads it afresh), so the page is told it was hidden and brought back as it would be.
    await page.evaluate(() => dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true })));
    await until("the run it set up to be forgotten", async () => (await api("GET", `api/runs/${run.id}`)).status === 404, 5000);
    const mark = await lib.statusMark(page);
    await page.evaluate(() => dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
    await lib.waitStatus(page, "Ready to run", { since: mark });
    const again = await newest();
    assert.notEqual(again.id, run.id);
    assert.deepEqual([again.phase, again.started], ["paused", false]);
    assert.equal((await listed(page, again.id)).shown, again.id);
    // It goes with the page too.
    await page.close();
    await until("the run set up again to go with the page", async () => (await api("GET", `api/runs/${again.id}`)).status === 404, 5000);
  });
});

test("Run on the run the page set up, once the server has forgotten it, sets it up again and runs it", SLOW, async () => {
  // A server that forgets a run never started a second after the last word about it, where
  // the default waits an hour.
  const where = mkdtempSync(join(tmpdir(), "vibe-rations-runs-"));
  const quick = await serve(where, ["--forget-unstarted", "1"]);
  try {
    // The 404 that Run gets for the run gone is how the page learns of it.
    await onPage("runs-forgotten", { url: quick.url, allow: /404\b.*\/api\/runs\/[^/\s]+\/resume\)?$/ }, async (page) => {
      await lib.waitReady(page);
      const run = await newest(quick.url);
      // The list of runs is no word about any of them.
      const listed = async () => (await api("GET", "api/runs", quick.url)).body.some((r) => r.id === run.id);
      await until("the server to forget the run", async () => !(await listed()), 10_000);
      await page.click("#tab-run");
      const mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStatus(page, "Done", { since: mark });
      const statuses = await page.evaluate((from) => window.__statuses.slice(from), mark);
      assert.deepEqual(
        statuses.filter((s) => ["Setting up", "Running"].includes(s)),
        ["Setting up", "Running"],
        statuses.join(", "),
      );
      const again = await newest(quick.url);
      assert.notEqual(again.id, run.id);
      assert.deepEqual([again.phase, again.started], ["done", true]);
    });
  } finally {
    await quick.stop();
    rmSync(where, { recursive: true, force: true });
  }
});

/// Opens the page on a server of its own, stopped and started again on the same address under
/// the open page once the page has set its run up, and runs `check(page, run, base)`: the
/// page's run, interrupted before anyone started it, and the server's address. The 409 that
/// Run gets for the run interrupted is how the page learns of it.
async function afterRestart(name, check) {
  const where = mkdtempSync(join(tmpdir(), "vibe-rations-runs-"));
  let other = await serve(where);
  // The page's requests on their way: the server stops once none has been for a while (the
  // examples' texts are fetched one at a time after the first set-up), so that none fails.
  let pending = 0;
  const prepare = (page) => {
    page.on("request", () => pending++);
    for (const end of ["requestfinished", "requestfailed"]) page.on(end, () => pending--);
  };
  try {
    await onPage(name, { url: other.url, prepare, allow: /409\b.*\/api\/runs\/[^/\s]+\/resume\)?$/ }, async (page) => {
      await lib.waitReady(page);
      const run = await newest(other.url);
      let since = Date.now();
      await until("the page's requests to be in", async () => {
        if (pending) since = Date.now();
        return Date.now() - since > 500;
      });
      await other.stop();
      other = await serve(where, [], new URL(other.url).host);
      const after = (await api("GET", `api/runs/${run.id}`, other.url)).body;
      assert.deepEqual([after.phase, after.started, after.live], ["interrupted", false, false]);
      await check(page, run, other.url);
    });
  } finally {
    await other.stop();
    rmSync(where, { recursive: true, force: true });
  }
}

test("Run on the run the page set up, interrupted by a restart of the server before it started, sets it up again and runs it", SLOW, () =>
  afterRestart("runs-interrupted", async (page, run, base) => {
    // Never started, it has no results: it reads as it did, with nothing under the list.
    const list = await listed(page, run.id);
    assert.equal(list.shown, run.id);
    assert.equal(new Map(list.options).get(run.id), "explosion · not started");
    assert.ok(await page.isHidden("#server-run"));
    await page.click("#tab-run");
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const statuses = await page.evaluate((from) => window.__statuses.slice(from), mark);
    assert.deepEqual(
      statuses.filter((s) => ["Setting up", "Running"].includes(s)),
      ["Setting up", "Running"],
      statuses.join(", "),
    );
    const again = await newest(base);
    assert.notEqual(again.id, run.id);
    assert.deepEqual([again.phase, again.started], ["done", true]);
    // The run interrupted, which can't be run, is forgotten: it has nothing to keep.
    assert.equal((await api("GET", `api/runs/${run.id}`, base)).status, 404);
  }),
);

test("Run, then Pause before Run's answer, on the run a restart interrupted before it started, set it up again, ready to run", SLOW, () =>
  afterRestart("runs-interrupted-twice", async (page, run, base) => {
    await page.click("#tab-run");
    // Run's 409 is held on its way until the second press, which asks for a pause, is in.
    let release;
    const held = new Promise((resolve) => (release = resolve));
    await page.route("**/resume", async (route) => {
      await held;
      await route.continue();
    });
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await page.click("#run");
    release();
    // The latest press was Pause: set up again, the run waits for Run.
    await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 20_000 });
    const statuses = await page.evaluate((from) => window.__statuses.slice(from), mark);
    assert.deepEqual(statuses, ["Setting up", "Ready to run"], statuses.join(", "));
    const again = await newest(base);
    assert.notEqual(again.id, run.id);
    assert.deepEqual([again.phase, again.started], ["paused", false]);
    await until("the run interrupted to be forgotten", async () => (await api("GET", `api/runs/${run.id}`, base)).status === 404, 5000);
    // And Run runs it.
    const ran = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: ran });
    assert.deepEqual([(await api("GET", `api/runs/${again.id}`, base)).body.phase], ["done"]);
  }),
);

test("another page's run, interrupted by a restart before it started, attaches as not started, and Run sets it up again there", SLOW, () =>
  afterRestart("runs-interrupted-attached", async (page, run, base) => {
    // A second page, which sets its own run up, then attaches the first page's from the list.
    const allow = /409\b.*\/api\/runs\/[^/\s]+\/resume\)?$/;
    const { page: other, context, errors } = await lib.openPage(browser, base, { query: "?example=explosion", allow });
    try {
      await lib.waitReady(other);
      const list = await listed(other, run.id);
      assert.equal(new Map(list.options).get(run.id), "explosion · not started");
      let mark = await lib.statusMark(other);
      await other.selectOption("#server-runs", run.id);
      // It never ran, so nothing stopped: no error, and nothing under the list.
      await lib.waitStatus(other, "Ready to run", { since: mark });
      assert.deepEqual(await lib.shownErrors(other), []);
      assert.ok(await other.isHidden("#server-run"));
      await other.click("#tab-run");
      mark = await lib.statusMark(other);
      await other.click("#run");
      await lib.waitStatus(other, "Done", { since: mark });
      const statuses = await other.evaluate((from) => window.__statuses.slice(from), mark);
      assert.deepEqual(
        statuses.filter((s) => ["Setting up", "Running"].includes(s)),
        ["Setting up", "Running"],
        statuses.join(", "),
      );
      const again = await newest(base);
      assert.notEqual(again.id, run.id);
      assert.deepEqual([again.phase, again.started], ["done", true]);
      // The first page's run is that page's to forget, or the server's in its time.
      assert.equal((await api("GET", `api/runs/${run.id}`, base)).status, 200);
      assert.deepEqual(await lib.shownErrors(other), []);
      await lib.screenshot(other, "runs-interrupted-attached-other");
    } finally {
      await context.close();
    }
    assert.deepEqual(errors, [], "unexpected errors on the second page");
  }),
);

test("a page closed with its run started, running or paused, leaves the run going on the server", SLOW, async () => {
  const runs = [];
  try {
    for (const paused of [false, true]) {
      await onPage(`runs-close-${paused ? "paused" : "running"}`, {}, async (page) => {
        await lib.waitReady(page);
        let mark = await lib.statusMark(page);
        await lib.applyConfig(page, long);
        await lib.waitStatus(page, "Ready to run", { since: mark });
        const run = await newest();
        runs.push(run.id);
        await page.click("#tab-run");
        mark = await lib.statusMark(page);
        await page.click("#run");
        await lib.waitStatus(page, "Running", { since: mark });
        await lib.waitStep(page, 5);
        if (paused) {
          mark = await lib.statusMark(page);
          await page.click("#run");
          await lib.waitStatus(page, "Paused", { since: mark });
        }
        await page.close();
        await lib.sleep(1000);
        const after = (await api("GET", `api/runs/${run.id}`)).body;
        assert.equal(after.phase, paused ? "paused" : "running", JSON.stringify(after));
        assert.equal(after.started, true);
      });
    }
  } finally {
    // Long runs share the machine with the other tests: gone once looked at.
    for (const id of runs) await api("DELETE", `api/runs/${id}`).catch(() => {});
  }
});

test("the list of runs says what each is in words that fit it, on a phone and a laptop, and shows the run the page is on", SLOW, async () => {
  const done = await runToEnd(tiny, "a-configuration-with-a-rather-long-name.toml");
  try {
    await onPage("runs-list", { viewport: { width: 360, height: 800 } }, async (page) => {
      await lib.waitReady(page);
      const own = await newest();
      let list = await listed(page, done.id);
      // The run the page set up, never started, shown; the one run to its end, named.
      assert.equal(list.shown, own.id);
      const text = new Map(list.options);
      assert.equal(text.get(own.id), "explosion · not started");
      assert.match(text.get(done.id), /^a-config.* · done$/);
      assert.match(list.options[0][1], /^\d+ runs? on the server$/);
      assert.deepEqual(await page.evaluate(unfitting), [], "on a 360 px phone");
      // Attached, the finished run is the one shown, with its files and Delete under it; its
      // wavefield is still in the server's memory, so it has more than its results.
      const mark = await lib.statusMark(page);
      await page.selectOption("#server-runs", done.id);
      await lib.waitStatus(page, "Done", { since: mark });
      list = await listed(page, done.id);
      assert.equal(list.shown, done.id);
      assert.ok(await page.isVisible("#server-run"));
      assert.ok(await page.isHidden("#server-run-note"));
      await lib.waitUntil(page, "its outputs", () => /^Outputs: \d+ files?, /.test(document.querySelector("#server-run-summary").textContent));
      // The run the page had set up to show and never started went when this one came.
      await until("the page's run never started to go", async () => (await api("GET", `api/runs/${own.id}`)).status === 404);
      // Drawn in a laptop's sidebar, the narrowest it is drawn, its words are fitted again.
      await page.setViewportSize({ width: 1280, height: 900 });
      await lib.waitUntil(page, "the list's words to fit a laptop's sidebar", `(${unfitting})().length === 0`);
      await listed(page, done.id);
      assert.deepEqual(await page.evaluate(unfitting), [], "in a laptop's sidebar");
      // And any run there could be, its name cut to fit.
      assert.deepEqual(await page.evaluate(unfittingAnyRun), [], "in a laptop's sidebar");
    });
  } finally {
    await api("DELETE", `api/runs/${done.id}`);
  }
});

test("a finished run whose wavefield the server let go shows its results only, its files to download, and goes once Delete is confirmed", SLOW, async () => {
  // Run to its end, then the server stopped and started again: the run keeps its files, and
  // has no wavefield in memory.
  const where = mkdtempSync(join(tmpdir(), "vibe-rations-runs-"));
  let other = await serve(where);
  try {
    const done = await runToEnd(tiny, "tiny.toml", other.url);
    await other.stop();
    other = await serve(where);
    const before = (await api("GET", `api/runs/${done.id}`, other.url)).body;
    assert.deepEqual([before.phase, before.live], ["done", false]);
    const asked = [];
    const prepare = async (page) => {
      page.on("request", (r) => asked.push(new URL(r.url())));
      // The model under the section of the run the page sets up, held back, is still on its way
      // when the page attaches to another: the run it set up is forgotten once that is in, not
      // before (it would find the run gone, a 404).
      await page.route(/\/underlay\?/, async (route) => {
        await lib.sleep(1500);
        await route.continue();
      });
    };
    await onPage("runs-results-only", { url: other.url, prepare }, async (page) => {
      await lib.waitReady(page);
      assert.match(new Map((await listed(page, done.id)).options).get(done.id), /^tiny · done · results only$/);
      let mark = await lib.statusMark(page);
      const from = asked.length;
      await page.selectOption("#server-runs", done.id);
      await lib.waitStatus(page, "Done", { since: mark });
      // What it has: its configuration, its numbers, its end; no picture asked of it.
      assert.equal(await page.inputValue("#editor"), tiny);
      assert.equal(await page.textContent("#stat-step"), `${done.total_steps} / ${done.total_steps}`);
      assert.equal(await page.inputValue("#server-runs"), done.id);
      assert.ok(await page.isVisible("#server-run-note"));
      await lib.waitUntil(page, "its outputs", () => /^Outputs: \d+ files?, /.test(document.querySelector("#server-run-summary").textContent));
      // Asked of it, not of the run the page set up, whose first frame may still be asking for
      // its own after `from` (one run in 10 to 16 counted its underlay).
      const drawn = asked.slice(from).filter((u) => u.pathname.startsWith(`/api/runs/${done.id}/`) && /\/(section|underlay|gather|volume)$/.test(u.pathname));
      assert.deepEqual(drawn.map(String), []);
      // Its files, each a download: vz's traces as the server has them.
      await page.click("#server-run summary");
      const written = new Uint8Array(await (await fetch(new URL(`api/runs/${done.id}/outputs/vz.npy`, other.url))).arrayBuffer());
      const [file] = await Promise.all([page.waitForEvent("download"), page.click('#server-run-files a[download="vz.npy"]')]);
      assert.deepEqual(new Uint8Array(await readFile(await file.path())), written);
      // And from the gather's Traces button, from the same file.
      const [traces] = await Promise.all([page.waitForEvent("download"), page.click("#download-traces")]);
      assert.deepEqual(new Uint8Array(await readFile(await traces.path())), written);
      // Delete, not confirmed: it stays.
      page.once("dialog", (dialog) => dialog.dismiss());
      await page.click("#server-run-delete");
      await lib.sleep(500);
      assert.equal((await api("GET", `api/runs/${done.id}`, other.url)).status, 200);
      // Confirmed: it goes, and the page sets its configuration up afresh, a run of its own.
      let question;
      page.once("dialog", (dialog) => {
        question = dialog.message();
        return dialog.accept();
      });
      mark = await lib.statusMark(page);
      await page.focus("#server-run-delete");
      await page.keyboard.press("Enter");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      assert.match(question, /^Delete the run “tiny” and all its results from the server\?/);
      // From the keyboard, the place kept: the list, not the page.
      assert.equal(await page.evaluate(() => document.activeElement.id), "server-runs");
      assert.equal((await api("GET", `api/runs/${done.id}`, other.url)).status, 404);
      const again = await newest(other.url);
      assert.notEqual(again.id, done.id);
      assert.equal(again.started, false);
      const list = await listed(page, again.id);
      assert.ok(!list.options.some(([id]) => id === done.id));
      assert.equal(list.shown, again.id);
      assert.ok(await page.isHidden("#server-run"));
    });
  } finally {
    await other.stop();
    rmSync(where, { recursive: true, force: true });
  }
});
