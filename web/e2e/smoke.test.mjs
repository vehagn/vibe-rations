// The built page (web/dist) in headless Chromium: it starts on every core when isolated and
// on one otherwise, runs, pauses and draws, refuses a broken configuration, offers the
// commands, fits a phone, and sets up every example, all without an unexpected error.
// `just web-e2e` runs it; web/e2e/out/ gets a screenshot of each state.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const tiny = await readFile(new URL("fixtures/tiny.toml", import.meta.url), "utf8");
// Whole runs on shared CPUs: room for the slowest machine, though they take seconds here.
const SLOW = { timeout: 240_000 };

let browser, isolated, plain;

// One at a time, so that after() closes whatever started even when the rest failed to: a
// server left listening would keep the run from ever ending.
before(async () => {
  lib.clearScreenshots();
  isolated = await lib.servePage();
  plain = await lib.servePage({ plain: true });
  browser = await chromium.launch();
});

after(async () => {
  await browser?.close();
  for (const s of [isolated, plain]) {
    s?.server.closeAllConnections();
    s?.server.close();
  }
});

/// Opens the page, runs `check` on it, and fails on any unexpected error it ran into or any
/// message in the error box (unless `expectError`); the state it ends in (or fails in) is
/// saved as `name`.png.
async function withPage(name, { server = isolated, expectError = false, ...options }, check) {
  const { page, context, errors } = await lib.openPage(browser, server.url, options);
  try {
    await check(page);
    if (!expectError) assert.deepEqual(await lib.shownErrors(page), [], "the page showed an error");
    await lib.screenshot(page, name);
  } catch (e) {
    await lib.screenshot(page, `${name}-failed`).catch(() => {});
    // What the page ran into is most often why the check failed.
    if (errors.length) e.message += `\nunexpected errors: ${JSON.stringify(errors)}`;
    throw e;
  } finally {
    await context.close();
  }
  assert.deepEqual(errors, [], "unexpected errors");
}

const threadHelpers = (page) => page.workers().filter((w) => /\/pkg-threads\/.*\/workerHelpers\.js$/.test(w.url()));

/// How many cores the browser reports.
const cores = (page) => page.evaluate(() => navigator.hardwareConcurrency);

test("starts on every core when the page is cross-origin isolated", SLOW, (t) =>
  withPage("isolated", {}, async (page) => {
    await lib.waitReady(page, { timeout: 10_000 });
    assert.equal(await page.evaluate(() => self.crossOriginIsolated), true);
    const n = await cores(page);
    assert.equal(await page.textContent("#stat-threads"), String(n));
    // On one core the page runs the single-threaded build.
    if (n < 2) return t.skip("one core: the threaded build isn't used");
    assert.ok(threadHelpers(page).length > 0, "no worker runs the threaded build's helper");
  }),
);

test("runs on one thread when the page isn't isolated", SLOW, () =>
  withPage("plain", { server: plain }, async (page) => {
    await lib.waitReady(page);
    assert.equal(await page.evaluate(() => self.crossOriginIsolated), false);
    assert.equal(await page.textContent("#stat-threads"), "1 (page not isolated)");
    assert.deepEqual(threadHelpers(page), []);
  }),
);

test("runs on one thread when asked to", SLOW, (t) =>
  withPage("threads-1", { query: "?threads=1" }, async (page) => {
    await lib.waitReady(page);
    assert.equal(await page.textContent("#stat-threads"), "1");
    assert.deepEqual(threadHelpers(page), []);
    // Without ?threads=1 the page would run one thread on one core anyway.
    if ((await cores(page)) < 2) t.skip("one core: one thread is the default");
  }),
);

test("runs, pauses and draws the wavefield", SLOW, () =>
  withPage("paused", {}, async (page) => {
    await lib.waitReady(page);
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 60);
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    const [step, total] = await lib.steps(page);
    assert.ok(step >= 60 && step < total, `paused at ${step} of ${total}`);
    const colours = await lib.canvasColours(page, "#section");
    assert.ok(colours > 100, `the section shows ${colours} colours: no wavefield`);
  }),
);

test("runs a small configuration to the end", SLOW, () =>
  withPage("done", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.match(await page.textContent("#info"), /41 × 41 × 31 nodes/);
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const [step, total] = await lib.steps(page);
    assert.ok(step === total && total > 0, `stopped at ${step} of ${total}`);
    const colours = await lib.canvasColours(page, "#gather");
    assert.ok(colours > 100, `the gather shows ${colours} colours: no traces`);
  }),
);

test("shows a configuration error and won't run it", SLOW, () =>
  withPage("error", { expectError: true }, async (page) => {
    await lib.waitReady(page);
    const toml = await page.inputValue("#editor");
    const misspelt = toml.replace(/^duration =/m, "durration =");
    assert.notEqual(misspelt, toml, "the example has no `duration =` to misspell");
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, misspelt);
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    assert.ok(await page.isVisible("#error"));
    assert.match(await page.textContent("#error"), /durration/);
    await page.click("#tab-run");
    assert.ok(await page.isDisabled("#run"));
  }),
);

test("lists the commands and downloads the configuration", SLOW, () =>
  withPage("command", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-command");
    await page.waitForSelector("#commands li code");
    const commands = await page.$$eval("#commands li code", (codes) => codes.map((c) => c.textContent));
    const file = await page.inputValue("#command-file");
    // The local run, and the remote one, which also starts `vibe-rations run`.
    assert.ok(commands.includes(`vibe-rations run ${file}`), `no \`vibe-rations run ${file}\` in ${JSON.stringify(commands)}`);
    assert.ok(
      commands.some((c) => c.startsWith("vibe-rations run --remote ") && c.endsWith(` ${file}`)),
      `no \`vibe-rations run --remote … ${file}\` in ${JSON.stringify(commands)}`,
    );
    const [download] = await Promise.all([page.waitForEvent("download"), page.click("#download-toml")]);
    assert.equal(download.suggestedFilename(), file);
    assert.equal(await readFile(await download.path(), "utf8"), await page.inputValue("#editor"));
  }),
);

test("fits a phone's width", SLOW, () =>
  withPage("phone", { viewport: { width: 412, height: 839 } }, async (page) => {
    await lib.waitReady(page);
    for (const tab of ["run", "settings", "fwi", "command"]) {
      await page.click(`#tab-${tab}`);
      const [scroll, client] = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
      assert.ok(scroll <= client, `the ${tab} tab is ${scroll} px wide in a ${client} px window`);
    }
    await page.click("#tab-run");
  }),
);

test("sets up every example", SLOW, () =>
  withPage("examples", {}, async (page) => {
    const examples = await fetch(new URL("examples/index.json", isolated.url)).then((r) => r.json());
    assert.ok(examples.length > 0, "no examples");
    await lib.waitReady(page);
    for (const file of examples) {
      if ((await page.inputValue("#example")) !== file) {
        const mark = await lib.statusMark(page);
        await page.selectOption("#example", file);
        await lib.waitStatus(page, "Ready to run", { since: mark });
      }
      // The example's own grid, not the one before it.
      const toml = await fetch(new URL(`examples/${file}`, isolated.url)).then((r) => r.text());
      const points = toml.match(/^points\s*=\s*\[([^\]]*)\]/m)[1].split(",").map((n) => n.trim());
      assert.match(await page.textContent("#info"), new RegExp(`${points.join(" × ")} nodes`), file);
      await lib.screenshot(page, `example-${file.replace(/\.toml$/, "")}`);
    }
  }),
);
