// The built page (web/dist) under the ways it has gone wrong: requests faster than the solver
// answers them, a configuration applied while a run runs, a set-up that fails and is
// reverted, a solver that dies or never starts, files that don't arrive, and 2D grids. The
// races themselves are narrow in a browser; web/test/scheduler.test.mjs pins them down with a
// fake solver. `just web-e2e` runs this with the smoke tests.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const fixture = (name) => readFile(new URL(`fixtures/${name}`, import.meta.url), "utf8");
const tiny = await fixture("tiny.toml");
const SLOW = { timeout: 240_000 };

let browser, server;

before(async () => {
  server = await lib.servePage();
  browser = await chromium.launch();
});

after(async () => {
  await browser?.close();
  server?.server.closeAllConnections();
  server?.server.close();
});

const withPage = (name, options, check) => lib.withPage(browser, server.url, name, options, check);

/// The step the run shows, as a number.
const step = async (page) => (await lib.steps(page))[0];

test("six quick presses of Space leave the run paused, with one loop", SLOW, () =>
  withPage("space-six", {}, async (page) => {
    await lib.waitReady(page);
    // Away from the controls, where Space is the page's.
    await page.click("#section");
    let mark = await lib.statusMark(page);
    for (let i = 0; i < 6; i++) await page.keyboard.press(" ");
    await lib.waitStatus(page, "Paused", { since: mark });
    await lib.sleep(500);
    const paused = await step(page);
    await lib.sleep(500);
    assert.equal(await step(page), paused, "the run carried on after the last pause");
    assert.equal(await page.textContent("#status"), "Paused");
    assert.equal(await page.textContent("#run"), "Resume");
    // A held key repeats; it toggles once.
    mark = await lib.statusMark(page);
    for (let i = 0; i < 4; i++) await page.keyboard.down(" ");
    await page.keyboard.up(" ");
    await lib.waitStatus(page, "Running", { since: mark });
    await lib.waitStep(page, paused + 1);
    assert.equal(await page.textContent("#status"), "Running");
    mark = await lib.statusMark(page);
    await page.keyboard.press(" ");
    await lib.waitStatus(page, "Paused", { since: mark });
  }),
);

test("applying configurations during a live run sets the last one up", SLOW, () =>
  withPage("apply-running", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#run");
    await lib.waitStep(page, 5);
    // Each Apply replaces the run while its loop is mid-chunk or mid-picture.
    for (let i = 0; i < 4; i++) {
      const mark = await lib.statusMark(page);
      await lib.applyConfig(page, `${tiny}\n# ${i}\n`);
      await page.click("#tab-run");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      if (i === 3) break;
      await page.click("#run");
      await lib.waitStep(page, 1);
      await lib.sleep(50 * i);
    }
    assert.match(await page.textContent("#info"), /41 × 41 × 31 nodes/);
    assert.equal(await step(page), 0);
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const [done, total] = await lib.steps(page);
    assert.equal(done, total);
  }),
);

test("setting up a configuration drops the inversion of the one before", SLOW, () =>
  withPage("inversion-dropped", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inverting", { since: mark });
    assert.ok(await page.isVisible("#inversion-panel"));
    mark = await lib.statusMark(page);
    await page.click("#tab-settings");
    await lib.applyConfig(page, `${tiny}\n# another\n`);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    assert.ok(await page.isHidden("#inversion-panel"));
    assert.ok(await page.isDisabled("#fwi-stop"));
    assert.ok(await page.isEnabled("#fwi-gradient"));
  }),
);
