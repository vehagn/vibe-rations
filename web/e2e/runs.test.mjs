// The page's runs on `vibe-rations serve` (target/release/vibe-rations, or VIBE_RATIONS_BIN)
// over their lives (decision D7): a run the page set up and never started goes with the page,
// and a started one, running or paused, outlives it. Each test file that serves the page has
// a server of its own (here one, started afresh where a test needs one stopped and started
// again). Skipped, saying why, when the binary isn't built: `cargo build --release` first.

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
// The 3D explosion example, five times as long: still running for as long as a test needs.
const long = (await readFile(new URL("../../examples/explosion.toml", import.meta.url), "utf8")).replace(
  /^duration = 0\.8\b/m,
  "duration = 4.0",
);
assert.match(long, /^duration = 4\.0/m);

/// `vibe-rations serve` on `data` with `args` besides: { url, stop() }.
async function serve(data, args = []) {
  const server = spawn(BIN, ["serve", "--listen", "127.0.0.1:0", "--data", data, "--page", process.env.WEB_DIST ?? DIST, ...args], {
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
async function api(method, path, base = server.url) {
  const response = await fetch(new URL(path, base), { method });
  return { status: response.status, body: await response.json() };
}

/// The newest run on the server.
const newest = async () => (await api("GET", "api/runs")).body[0];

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
async function onPage(name, options, check) {
  const { page, context, errors } = await lib.openPage(browser, server.url, { query: "?example=explosion", ...options });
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
