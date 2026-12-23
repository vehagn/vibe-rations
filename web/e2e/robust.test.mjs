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
const flat = await fixture("explosion-2d.toml");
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
    // Away from the controls (and the play button over the section's middle), where Space is
    // the page's.
    await page.click("#section", { position: { x: 5, y: 5 } });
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

/// The worker the browser's inversion runs in, if there is one.
const inversionWorker = (page) => page.workers().findLast((w) => /\/worker\.js\?.*\bfor=inversion\b/.test(w.url()));

test("the inversion has a worker of its own: a run goes on while a unit of it holds that up", SLOW, () =>
  withPage("inversion-worker", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    const iterations = '#fwi [data-inversion="iterations"]';
    await page.fill(iterations, "20");
    await page.press(iterations, "Tab");
    mark = await lib.statusMark(page);
    await page.click("#fwi-run");
    await lib.waitStatus(page, "Inverting", { since: mark });
    const inverting = inversionWorker(page);
    assert.ok(inverting, "no worker of the inversion's own");
    // A unit that takes ten seconds: the inversion's worker hears nothing meanwhile.
    await inverting.evaluate(() => {
      setTimeout(() => {
        const end = Date.now() + 10_000;
        while (Date.now() < end);
      });
    });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    const asked = Date.now();
    await page.click("#run");
    await lib.waitStep(page, 1, { timeout: 8_000 });
    assert.ok(Date.now() - asked < 8_000);
    // Once the unit is done, the inversion stops, and leaves the run the status line.
    await page.click("#tab-fwi");
    await page.waitForFunction(() => document.querySelector("#fwi-stop").textContent === "Continue", null, { timeout: 60_000 });
    const statuses = (await page.evaluate(() => window.__statuses)).slice(mark);
    assert.equal(statuses[0], "Running", JSON.stringify(statuses));
    assert.ok(!statuses.includes("Inversion stopped"), JSON.stringify(statuses));
    // Another set-up ends it at once, worker and all.
    mark = await lib.statusMark(page);
    await page.click("#tab-settings");
    await lib.applyConfig(page, `${tiny}\n# another\n`);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    for (let i = 0; i < 50 && inversionWorker(page); i++) await lib.sleep(100);
    assert.equal(inversionWorker(page), undefined, "the inversion's worker is still there");
    await page.click("#tab-fwi");
    assert.ok(await page.isHidden("#inversion-panel"));
  }),
);

/// The page's latest worker that runs the solver (not the threaded build's helpers): one it
/// terminated may still be listed.
const solverWorker = (page) => page.workers().findLast((w) => /\/worker\.js(\?|$)/.test(w.url()));

/// After "Could not start": nothing that would ask for a set-up can be pressed, so the status
/// keeps saying so, and editing the configuration runs into no error.
async function nothingToAsk(page) {
  for (const id of ["#run", "#reset", "#example", "#apply", "#fwi-run", "#fwi-gradient"]) {
    assert.ok(await page.isDisabled(id), `${id} is enabled`);
  }
  await page.click("#tab-settings");
  await page.fill("#editor", "[grid]\npoints = [41, 41, 31]\n");
  await lib.sleep(600); // past the pause the page waits for in typing
  assert.equal(await page.textContent("#status"), "Could not start");
}

test("a page whose WebAssembly doesn't arrive says it can't start", SLOW, () =>
  withPage(
    "no-wasm",
    { expectError: true, allow: /\.wasm|WebAssembly|ERR_FAILED/, prepare: (page) => page.route("**/*.wasm", (r) => r.abort()) },
    async (page) => {
      await lib.waitStatus(page, "Could not start", { error: true, timeout: 20_000 });
      assert.equal(await page.getAttribute("#status", "data-kind"), "error");
      assert.ok(await page.isVisible("#error"));
      assert.match(await page.textContent("#error"), /WebAssembly.*reload the page/);
      await nothingToAsk(page);
    },
  ),
);

test("a solver whose WebAssembly doesn't arrive says it can't start", SLOW, () =>
  withPage(
    "no-solver-wasm",
    {
      // Two threads, so the worker loads the threaded build, which the page itself doesn't.
      query: "?threads=2",
      expectError: true,
      allow: /\.wasm|WebAssembly|ERR_FAILED/,
      prepare: (page) => page.route("**/pkg-threads/*.wasm", (r) => r.abort()),
    },
    async (page) => {
      await lib.waitStatus(page, "Could not start", { error: true, timeout: 20_000 });
      assert.equal(await page.getAttribute("#status", "data-kind"), "error");
      assert.match(await page.textContent("#error"), /^The solver could not start: .*reload the page/);
      await nothingToAsk(page);
    },
  ),
);

test("without the list of examples the page says so and still runs a configuration", SLOW, () =>
  withPage(
    "no-examples",
    { expectError: true, allow: /examples\/index\.json/, prepare: (page) => page.route("**/examples/index.json", (r) => r.fulfill({ status: 404, body: "" })) },
    async (page) => {
      await lib.waitStatus(page, "Solver ready", { error: true, timeout: 20_000 });
      await page.waitForSelector("#error:not([hidden])");
      assert.match(await page.textContent("#error"), /list of examples.*Configuration \(TOML\)/);
      // Nothing to show yet: the form waits for a configuration, and says so.
      await page.click("#tab-settings");
      const nx = '[data-path="grid.points"][data-index="0"]';
      assert.ok(await page.isDisabled(nx), "the form is enabled with nothing to edit");
      assert.match(await page.textContent("#settings-error"), /once there is one/);
      // A configuration that fails, with nothing set up before it: nothing to revert to, so
      // no Revert, which would empty the editor.
      const bad = tiny.replace(/^duration =/m, "durration =");
      let mark = await lib.statusMark(page);
      await lib.applyConfig(page, bad);
      await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
      assert.ok(await page.isVisible("#apply"));
      assert.ok(await page.isHidden("#revert"));
      assert.equal(await page.inputValue("#editor"), bad);
      mark = await lib.statusMark(page);
      await lib.applyConfig(page, tiny);
      await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
      assert.ok(await page.isHidden("#error"));
      // And the form edits it.
      await page.fill(nx, "45");
      await page.press(nx, "Tab");
      assert.match(await page.inputValue("#editor"), /^points = \[45, 41, 31\]/m);
    },
  ),
);

test("a solver that dies is started again with the configuration it had", SLOW, () =>
  withPage("restarted", { expectError: true, allow: /the solver died on purpose/ }, async (page) => {
    await lib.waitReady(page);
    const grid = /101 × 1 × 67 nodes/;
    assert.match(await page.textContent("#info"), grid);
    await page.click("#run");
    await lib.waitStep(page, 20);
    // An exception nothing catches, as a broken worker throws.
    let mark = await lib.statusMark(page);
    await solverWorker(page).evaluate(() => setTimeout(() => {
      throw new Error("the solver died on purpose");
    }));
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    // Said without the browser's "Uncaught Error:", and with what it means for the run.
    assert.match(await page.textContent("#error"), /^The solver stopped \(the solver died on purpose\).*first step$/);
    assert.match(await page.textContent("#info"), grid);
    assert.equal(await step(page), 0);
    // WebAssembly that traps reports a fatal error; the page starts it again too.
    mark = await lib.statusMark(page);
    await solverWorker(page).evaluate(() =>
      postMessage({ type: "error", during: "run", message: "unreachable executed", fatal: true }),
    );
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    assert.match(await page.textContent("#error"), /unreachable executed/);
    await page.click("#run");
    await lib.waitStep(page, 20, { error: true });
    // Running again, the page works: the notice goes.
    assert.ok(await page.isHidden("#error"), "the restart's notice stays once the run goes on");
  }),
);

test("a finished run can be run again, from its first step", SLOW, () =>
  withPage("run-again", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const [done, total] = await lib.steps(page);
    assert.equal(done, total);
    assert.equal(await page.textContent("#run"), "Run again");
    assert.ok(await page.isEnabled("#run"));
    // Set up afresh, then run: from the first step, not the last.
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    assert.ok((await step(page)) < total, "the run didn't start again from its first step");
    const seen = (await page.evaluate(() => window.__statuses)).slice(mark);
    assert.ok(seen.indexOf("Setting up") >= 0 && seen.indexOf("Setting up") < seen.indexOf("Running"), JSON.stringify(seen));
    await lib.waitStatus(page, "Done", { since: mark });
    assert.equal(await page.textContent("#run"), "Run again");
  }),
);

test("a configuration that fails to set up leaves no picture, and Revert sets up the last that worked", SLOW, () =>
  withPage("revert", { expectError: true }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    assert.ok((await lib.canvasColours(page, "#section")) > 100, "no wavefield to begin with");
    const bad = tiny.replace(/^duration =/m, "durration =");
    assert.notEqual(bad, tiny);
    mark = await lib.statusMark(page);
    await lib.applyConfig(page, bad);
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    // Nothing is set up: the run before is gone, picture, numbers and all.
    assert.ok((await lib.canvasColours(page, "#section")) <= 1, "the picture of the run before is still there");
    assert.equal(await page.textContent("#stat-step"), "–");
    assert.equal(await page.textContent("#info"), "");
    assert.ok(await page.isDisabled("#run"));
    // Not the finished run's "Run again": there is no run.
    assert.equal(await page.textContent("#run"), "Run");
    // Nor its picture's title, scale and key, or its downloads.
    assert.equal(await page.textContent("#section-title"), "Wavefield");
    assert.ok(await page.isHidden("#section-legend"));
    assert.ok(await page.isHidden("#key"));
    assert.ok(await page.isDisabled("#download-section"));
    assert.ok(await page.isDisabled("#download-traces"));
    // The text that failed isn't what is set up, so Apply and Revert stay.
    assert.ok(await page.isVisible("#changes"));
    mark = await lib.statusMark(page);
    await page.click("#revert");
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    assert.equal(await page.inputValue("#editor"), tiny);
    assert.ok(await page.isHidden("#changes"));
    assert.ok(await page.isHidden("#error"));
    assert.match(await page.textContent("#info"), /41 × 41 × 31 nodes/);
    assert.ok(await page.isEnabled("#run"));
    assert.ok(await page.isEnabled("#download-traces"));
  }),
);

test("a configuration that fails to set up during a live run leaves Run, not Resume", SLOW, () =>
  withPage("bad-apply-running", { expectError: true }, async (page) => {
    await lib.waitReady(page);
    // The run's loop sends a frame or two after the page asked for the set-up: they are the
    // replaced run's.
    for (let i = 0; i < 2; i++) {
      await page.click("#tab-run");
      let mark = await lib.statusMark(page);
      await page.click("#run");
      await lib.waitStatus(page, "Running", { since: mark, error: true });
      await lib.waitStep(page, (await step(page)) + 10, { error: true });
      mark = await lib.statusMark(page);
      await lib.applyConfig(page, "this is = not [toml");
      await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
      await lib.sleep(300);
      assert.equal(await page.textContent("#run"), "Run");
      assert.ok(await page.isDisabled("#run"));
      assert.equal(await page.textContent("#stat-step"), "–");
      mark = await lib.statusMark(page);
      await page.click("#revert");
      await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    }
  }),
);

test("an edit to the inversion alone leaves nothing to apply; Apply stays in view", SLOW, () =>
  withPage("inversion-edit", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-fwi");
    const iterations = '#fwi [data-inversion="iterations"]';
    await page.fill(iterations, "3");
    await page.press(iterations, "Tab");
    assert.match(await page.inputValue("#editor"), /^iterations = 3$/m);
    assert.ok(await page.isHidden("#changes"), "an [inversion] edit shows Apply");
    // An edit to the run does, and Apply stays in view down the Settings tab.
    await page.click("#tab-settings");
    const nx = '[data-path="grid.points"][data-index="0"]';
    await page.fill(nx, "61");
    await page.press(nx, "Tab");
    await page.waitForSelector("#changes:not([hidden])");
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    const [top, bottom, height] = await page.$eval("#apply", (b) => [b.getBoundingClientRect().top, b.getBoundingClientRect().bottom, innerHeight]);
    assert.ok(top >= 0 && bottom <= height, `Apply is at ${top}–${bottom} px in a ${height} px window`);
    // Revert takes back the edit to the run, and keeps the one to the inversion, which was
    // never shown as waiting to be applied.
    const edits = async () => {
      const text = await page.inputValue("#editor");
      return { nx: /^points = \[(\d+)/m.exec(text)?.[1], iterations: /^iterations = (\d+)$/m.exec(text)?.[1] };
    };
    await page.click("#revert");
    assert.deepEqual(await edits(), { nx: "101", iterations: "3" });
    assert.ok(await page.isHidden("#changes"));
    // So does it when the inversion's edit comes after the run's.
    await page.fill(nx, "63");
    await page.press(nx, "Tab");
    await page.click("#tab-fwi");
    await page.fill(iterations, "5");
    await page.press(iterations, "Tab");
    await page.click("#revert");
    assert.deepEqual(await edits(), { nx: "101", iterations: "5" });
    assert.equal(await page.inputValue(iterations), "5");
  }),
);

test("the example chosen last is set up, whichever arrives last", SLOW, () =>
  withPage(
    "examples-late",
    {
      // The first example chosen is slow to come.
      prepare: (page) =>
        page.route("**/examples/layered.toml", async (route) => {
          await lib.sleep(1500);
          await route.continue().catch(() => {}); // the page may be gone by then
        }),
    },
    async (page) => {
      await lib.waitReady(page);
      await page.selectOption("#example", "layered.toml");
      await lib.sleep(100);
      const mark = await lib.statusMark(page);
      await page.selectOption("#example", "sphere-inversion.toml");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      // Past the slow one's arrival.
      await lib.sleep(2500);
      const wanted = await page.evaluate(() => fetch("examples/sphere-inversion.toml").then((r) => r.text()));
      assert.equal(await page.inputValue("#example"), "sphere-inversion.toml");
      assert.equal(await page.inputValue("#editor"), wanted);
      assert.equal(await page.inputValue("#command-file"), "sphere-inversion.toml");
      assert.match(await page.textContent("#info"), /36 × 32 × 26 nodes/);
      assert.equal(await page.textContent("#status"), "Ready to run");
    },
  ),
);

test("Revert after an example that fails to set up goes back to the example that worked", SLOW, () =>
  withPage(
    "revert-example",
    {
      expectError: true,
      allow: /nowhere|ERR_FAILED/,
      prepare: async (page) => {
        // An example whose model files don't arrive at all (no answer, not an HTTP error).
        const broken = tiny
          .replace(/^# .*$/m, "# An example whose model files never arrive.")
          .replace(/\[\[model\.layer\]\][^[]*/, '[model.files]\nvp = "nowhere/vp.npy"\nvs = "nowhere/vs.npy"\nrho = "nowhere/rho.npy"\n\n');
        assert.notEqual(broken, tiny);
        await page.route("**/examples/layered.toml", (r) => r.fulfill({ body: broken, contentType: "text/plain" }));
        await page.route("**/examples/nowhere/**", (r) => r.abort());
      },
    },
    async (page) => {
      await lib.waitReady(page);
      const shown = () =>
        page.evaluate(() => ({
          example: document.querySelector("#example").value,
          file: document.querySelector("#command-file").value,
          description: document.querySelector("#example-description").textContent,
        }));
      const before = await shown();
      assert.equal(before.example, "explosion-2d.toml");
      let mark = await lib.statusMark(page);
      await page.selectOption("#example", "layered.toml");
      await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
      // The error names the file that didn't come.
      assert.match(await page.textContent("#error"), /fetching the model file nowhere\/vp\.npy/);
      assert.equal((await shown()).file, "layered.toml");
      mark = await lib.statusMark(page);
      await page.click("#revert");
      await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
      assert.deepEqual(await shown(), before);
      assert.match(await page.textContent("#info"), /101 × 1 × 67 nodes/);
      assert.ok(await page.isHidden("#changes"));
    },
  ),
);

test("the block kept in view covers no field focused under it", SLOW, () =>
  withPage("focus-clear", { viewport: { width: 1440, height: 900 } }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const nx = '[data-path="grid.points"][data-index="0"]';
    await page.fill(nx, "61");
    await page.press(nx, "Tab");
    await page.waitForSelector("#changes:not([hidden])");
    // Back up the Settings tab from the editor, a field at a time, as a keyboard does.
    await page.focus("#editor");
    let stops = 0;
    for (;;) {
      await page.keyboard.press("Shift+Tab");
      const where = await page.evaluate(() => {
        const e = document.activeElement;
        const [field, block] = [e.getBoundingClientRect(), document.querySelector(".pending").getBoundingClientRect()];
        const name = e.dataset.path ? `${e.dataset.path}[${e.dataset.index ?? ""}]` : e.id || e.tagName;
        return { inside: Boolean(e.closest("#settings")), name, top: field.top, bottom: field.bottom, below: block.bottom };
      });
      if (!where.inside) break;
      stops += 1;
      assert.ok(where.top >= where.below, `${where.name} at ${where.top}–${where.bottom} px is under the block (to ${where.below} px)`);
    }
    assert.ok(stops > 20, `only ${stops} fields`);
  }),
);

test("on a phone, an error kept in view stays a few lines, its quote lined up", SLOW, () =>
  withPage("phone-error", { expectError: true, viewport: { width: 390, height: 844 } }, async (page) => {
    await lib.waitReady(page);
    const mark = await lib.statusMark(page);
    // The line quoted is wider than the phone, as a line with a comment often is.
    const comment = "# a comment long enough to be wider than a phone held upright";
    await lib.applyConfig(page, tiny.replace(/^duration = (.*)$/m, `durration = $1  ${comment}`));
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    // It scrolls within its box: the page doesn't grow wider than the window.
    const [scroll, client] = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
    assert.ok(scroll <= client, `the page is ${scroll} px wide in a ${client} px window`);
    // Scrolled down the Settings tab, the block is stuck at the top.
    await page.evaluate(() => window.scrollTo(0, document.querySelector("#settings").getBoundingClientRect().top + scrollY + 300));
    const height = await page.$eval(".pending", (p) => p.getBoundingClientRect().height);
    assert.ok(height <= 0.2 * 844, `the block kept in view is ${height} px tall`);
    // The quoted line and its caret, in a monospace block.
    const quote = await page.$eval("#error pre", (pre) => [pre.textContent, getComputedStyle(pre).fontFamily]);
    assert.match(quote[0], /^ +\|\n\d+ \| durration = 0\.3 +# a comment .+\n +\| \^+$/);
    assert.match(quote[1], /mono/i);
    assert.match(await page.textContent("#error"), /unknown field `durration`/);
  }),
);

test("a 2D grid shows its x–z plane, SH and kind, and gets a disc for a sphere", SLOW, () =>
  withPage("2d-planes", { query: "?example=explosion" }, async (page) => {
    await lib.waitReady(page);
    // A 3D run seen on its xy plane, then a 2D one: the planes across y are a node thick.
    await page.check('input[name="plane"][value="xy"]', { force: true });
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, flat);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    const info = await page.textContent("#info");
    assert.match(info, /161 × 1 × 101 nodes: 2D plane strain, sources per metre of line/);
    // Spacing and extent along x and z alone, and what steps it.
    assert.match(info, /Spacing10 × 10 m \(x × z\)/);
    assert.match(info, /Extent1600 m × 1000 m \(x × z\)/);
    assert.match(info, /Kernelsplain loops/);
    await page.click("#tab-run");
    for (const plane of ["xy", "yz"]) {
      assert.ok(await page.isHidden(`label:has(> input[name="plane"][value="${plane}"])`), `the ${plane} plane is offered`);
    }
    assert.ok(await page.isChecked('input[name="plane"][value="xz"]'));
    assert.ok(await page.isHidden("#position-field"), "a position across y is offered");
    assert.equal(await page.textContent("#field-vy"), "vySH");
    assert.ok(await page.isVisible("#field-vy .sh"));
    // One node across y is a valid ny.
    await page.click("#tab-settings");
    const ny = '[data-path="grid.points"][data-index="1"]';
    assert.equal(await page.inputValue(ny), "1");
    assert.ok(await page.$eval(ny, (input) => input.validity.valid), "the form refuses ny = 1");
    assert.ok(await page.isChecked("#two-d"));
    // A sphere's radius from x and z, not from y's none: an eighth of the smaller extent.
    await page.click("#sphere-add");
    const sphere = await page.$$eval("#spheres tbody tr:first-child input", (inputs) => inputs.map((i) => Number(i.value)));
    assert.deepEqual(sphere.slice(0, 4), [800, 0, 500, 125]);
    await page.click("#revert");
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 100);
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    assert.equal(await page.textContent("#section-title"), "Vertical velocity (vz) on the x–z plane, in 2D");
    const colours = await lib.canvasColours(page, "#section");
    assert.ok(colours > 100, `the xz section shows ${colours} colours: no wavefield`);
    // Back to a 3D run, the planes across y come back, and vy is no longer SH.
    mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    assert.ok(await page.isVisible(`label:has(> input[name="plane"][value="xy"])`));
    assert.ok(await page.isVisible("#position-field"));
    assert.ok(await page.isHidden("#field-vy .sh"));
    assert.doesNotMatch(await page.textContent("#info"), /2D/);
  }),
);

test("the Settings tab's 2D switch makes a run 2D and takes it back", SLOW, () =>
  withPage("2d-switch", { query: "?example=explosion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    assert.equal(await page.isChecked("#two-d"), false);
    const points = async () => /^points = \[([^\]]*)\]/m.exec(await page.inputValue("#editor"))[1];
    const memory = await page.textContent("#memory-total");
    await page.check("#two-d");
    assert.equal(await points(), "101, 1, 67");
    const text = await page.inputValue("#editor");
    assert.match(text, /^position = \[600\.0, 0\.0, 300\.0\]/m);
    // Comments stay; the time-dispersion transform goes off, saying why (a 2D trace's tail
    // never ends).
    assert.match(text, /^# An explosion 300 m under a free surface/);
    assert.match(text, /^remove_time_dispersion = false  # 2D: /m);
    // The memory line follows before Apply, which the switch asks for.
    await page.waitForFunction((before) => document.querySelector("#memory-total").textContent !== before, memory);
    assert.ok(await page.isVisible("#changes"));
    let mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.match(await page.textContent("#info"), /101 × 1 × 67 nodes: 2D plane strain/);
    // Back to 3D with the nodes across y it had, the source in their middle.
    await page.uncheck("#two-d");
    assert.equal(await points(), "101, 101, 67");
    assert.match(await page.inputValue("#editor"), /^position = \[600\.0, 600\.0, 300\.0\]/m);
    assert.doesNotMatch(await page.inputValue("#editor"), /^remove_time_dispersion/m);
    // A 2D example has no nodes across y to go back to: as many as the smaller of x and z.
    mark = await lib.statusMark(page);
    await page.selectOption("#example", "explosion-2d.toml");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.ok(await page.isChecked("#two-d"));
    await page.uncheck("#two-d");
    assert.equal(await points(), "101, 67, 67");
    assert.match(await page.inputValue("#editor"), /^position = \[600\.0, 396\.0, 300\.0\]/m);
    assert.ok(await page.isVisible("#changes"));
  }),
);

test("the 2D switch takes the FWI tab's true model along, so a 2D inversion has something to find", SLOW, () =>
  withPage("2d-switch-truth", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    const centre = async () => /^center = \[([^\]]*)\]/m.exec(await page.inputValue("#truth"))[1];
    assert.equal(await centre(), "175.0, 155.0, 115.0");
    await page.click("#tab-settings");
    await page.check("#two-d");
    // Its sphere on the 2D grid's one plane, y = 0, as the sources are.
    assert.equal(await centre(), "175.0, 0.0, 115.0");
    let mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inversion done", { since: mark });
    // The true model differs from the start: a gradient, not a blank picture.
    await lib.waitUntil(page, "a picture of the gradient", () => /^vs: −gradient/.test(document.querySelector("#inversion-title").textContent));
    assert.ok((await lib.canvasColours(page, "#inversion")) > 100, "a blank gradient: the true model is the start");
    // A true model written by hand keeps what it says, its sphere back in the middle in 3D.
    await page.fill("#truth", (await page.inputValue("#truth")).replace(/^radius = .*$/m, "radius = 30.0"));
    await page.click("#tab-settings");
    await page.uncheck("#two-d");
    assert.equal(await centre(), "175.0, 155.0, 115.0");
    assert.match(await page.inputValue("#truth"), /^radius = 30\.0$/m);
  }),
);

test("an example starts where its first snapshot looks", SLOW, () =>
  withPage(
    "first-look",
    {
      query: "?example=layered",
      // An example without snapshots.
      prepare: (page) =>
        page.route("**/examples/sphere-inversion.toml", async (route) => {
          const text = await (await route.fetch()).text();
          const bare = text.replace(/\[\[snapshot\]\][^[]*/g, "");
          assert.notEqual(bare, text);
          await route.fulfill({ body: bare, contentType: "text/plain" });
        }),
    },
    async (page) => {
      await lib.waitReady(page);
      // layered.toml's surface snapshots: vz on the xy plane at z = 0.
      const view = () =>
        page.evaluate(() => ({
          field: document.querySelector('input[name="field"]:checked').value,
          plane: document.querySelector('input[name="plane"]:checked').value,
          position: document.querySelector("#position").value,
          label: document.querySelector("#position-label").textContent,
        }));
      assert.deepEqual(await view(), { field: "vz", plane: "xy", position: "0", label: "z = 0 m" });
      // Its title comes with its first picture, after the set-up.
      await page.waitForFunction(() => document.querySelector("#section-title").textContent !== "Wavefield", null, { timeout: 10_000 });
      assert.equal(await page.textContent("#section-title"), "Layered 3D · vertical velocity (vz) on the xy plane at z = 0 m");
      // Its layers: faster rock below, which the key says is darker. No source on this plane.
      const key = await page.$$eval("#key li", (items) => items.map((i) => i.textContent));
      assert.deepEqual(key, ["receivers", "darker band: absorbing layers", "darker: faster rock"]);
      // explosion.toml's: the xz plane through the source.
      await page.check('input[name="field"][value="vx"]', { force: true });
      let mark = await lib.statusMark(page);
      await page.selectOption("#example", "explosion.toml");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      assert.deepEqual(await view(), { field: "vz", plane: "xz", position: "50", label: "y = 600 m" });
      // Without a snapshot, the xz plane through the first source, in the field chosen.
      await page.check('input[name="field"][value="vx"]', { force: true });
      await page.check('input[name="plane"][value="yz"]', { force: true });
      mark = await lib.statusMark(page);
      await page.selectOption("#example", "sphere-inversion.toml");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      assert.deepEqual(await view(), { field: "vx", plane: "xz", position: "16", label: "y = 160 m" });
      // A configuration applied keeps the plane chosen.
      await page.check('input[name="plane"][value="xy"]', { force: true });
      mark = await lib.statusMark(page);
      await lib.applyConfig(page, tiny);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      assert.equal((await view()).plane, "xy");
    },
  ),
);

test("editing a table's cell keeps the focus where Tab takes it", SLOW, () =>
  withPage("table-focus", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const cells = "#layers tbody tr:first-child input";
    await page.fill(`${cells} >> nth=1`, "3100");
    await page.press(`${cells} >> nth=1`, "Tab");
    assert.match(await page.inputValue("#editor"), /^vp = 3100/m);
    // The next cell, vs, has the focus: the row was updated in place, not replaced.
    const focused = await page.evaluate(() => {
      const e = document.activeElement;
      return e?.closest("#layers") ? [...e.closest("tr").querySelectorAll("input")].indexOf(e) : e?.tagName;
    });
    assert.equal(focused, 2);
  }),
);

test("the misfit chart follows the window's size", SLOW, () =>
  withPage("misfit-resized", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    const iterations = '#fwi [data-inversion="iterations"]';
    await page.fill(iterations, "1");
    await page.press(iterations, "Tab");
    mark = await lib.statusMark(page);
    await page.click("#fwi-run");
    await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 120_000 });
    // A live region announces each status once, not once per unit of the inversion.
    assert.deepEqual((await page.evaluate(() => window.__statuses)).slice(mark), ["Inverting", "Inversion done"]);
    assert.ok(await page.isVisible("#misfit"), "no misfit chart");
    // Its pixels match its box, before and after the window narrows: beside the model at
    // 1280 px, under it and wider at 1000.
    const fits = () => page.$eval("#misfit", (c) => [c.width, Math.round(c.getBoundingClientRect().width)]);
    const [before, box] = await fits();
    assert.equal(before, box);
    await page.setViewportSize({ width: 1000, height: 900 });
    await lib.sleep(300);
    const [after, resized] = await fits();
    assert.notEqual(resized, box, "the chart kept its size");
    assert.equal(after, resized, "the chart wasn't redrawn at its new size");
  }),
);

/// Records what the page posts to its workers, as window.__posted.
const recordPosts = (page) =>
  page.addInitScript(() => {
    window.__posted = [];
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, ...rest) {
      window.__posted.push(message);
      return post.call(this, message, ...rest);
    };
  });

/// What the page has posted of `type`.
const posted = (page, type) => page.evaluate((type) => window.__posted.filter((m) => m.type === type), type);

/// Hides or shows the page as a background tab would, as far as the page can tell.
const setHidden = (page, hidden) =>
  page.evaluate((hidden) => {
    Object.defineProperty(document, "hidden", { value: hidden, configurable: true });
    Object.defineProperty(document, "visibilityState", { value: hidden ? "hidden" : "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
  }, hidden);

test("nothing is drawn that can't be seen: a hidden page, a gather without its panel", SLOW, () =>
  // The 3D explosion: hidden, a run isn't paced, and the 2D one would be over at once.
  withPage("hidden", { query: "?example=explosion", prepare: recordPosts }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 10);
    // Hidden, the run goes on without pictures. The chunk under way when the page changes
    // ends as it began, so each check waits for two more frames.
    const frames = async (n) => {
      for (let i = 0; i < n; i++) await lib.waitStep(page, (await step(page)) + 1);
    };
    const picture = () => page.$eval("#section", (c) => c.toDataURL());
    await setHidden(page, true);
    assert.equal((await posted(page, "live")).at(-1).on, false);
    await frames(2);
    const hidden = await picture();
    await frames(2);
    assert.equal(await picture(), hidden, "a hidden page drew pictures");
    // Shown again, they come back.
    await setHidden(page, false);
    assert.equal((await posted(page, "live")).at(-1).on, true);
    await frames(2);
    assert.notEqual(await picture(), hidden, "no pictures once shown again");
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    // One receiver: no gather panel, and no gather asked for.
    const one = tiny.replace(/\[\[receivers\.line\]\][^]*$/, "[[receivers.point]]\nposition = [200.0, 200.0, 0.0]\n");
    assert.notEqual(one, tiny);
    mark = await lib.statusMark(page);
    await lib.applyConfig(page, one);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.ok(await page.isHidden("#gather-panel"));
    assert.equal((await posted(page, "view")).at(-1).view.gather, null);
  }),
);

test("the status lines are announced, and the pulse keeps still for reduced motion", SLOW, () =>
  withPage("reduced-motion", { context: { reducedMotion: "reduce" } }, async (page) => {
    for (const id of ["#status", "#fwi-stage"]) {
      assert.equal(await page.getAttribute(id, "role"), "status", id);
      assert.equal(await page.getAttribute(id, "aria-live"), "polite", id);
    }
    await lib.waitReady(page);
    // Each status is written once: a live region may announce text written again unchanged.
    let mark = await lib.statusMark(page);
    await page.click("#reset");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await lib.sleep(300);
    assert.deepEqual((await page.evaluate(() => window.__statuses)).slice(mark), ["Setting up", "Ready to run"]);
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    const pulse = () => page.$eval("#status", (s) => getComputedStyle(s, "::before").animationName);
    assert.equal(await pulse(), "none");
    await page.emulateMedia({ reducedMotion: "no-preference" });
    assert.equal(await pulse(), "pulse");
    await page.click("#run");
  }),
);

test("the tabs follow the arrow keys, Home and End, as a tab list does; Tab stops at the one shown", SLOW, () =>
  withPage("tab-keys", {}, async (page) => {
    await lib.waitReady(page);
    const shown = () =>
      page.evaluate(() => ({
        focused: document.activeElement.id,
        selected: document.querySelector('[role="tab"][aria-selected="true"]').id,
        panel: document.querySelector(".tab-panel:not([hidden])").dataset.panel,
        stops: [...document.querySelectorAll('[role="tab"]')].filter((t) => t.tabIndex === 0).map((t) => t.id),
      }));
    const at = (id) => ({ focused: id, selected: id, panel: id.slice(4), stops: [id] });
    await page.focus("#tab-run");
    await page.keyboard.press("ArrowRight");
    assert.deepEqual(await shown(), at("tab-settings"));
    await page.keyboard.press("End");
    assert.deepEqual(await shown(), at("tab-plan"));
    // Round from either end.
    await page.keyboard.press("ArrowRight");
    assert.deepEqual(await shown(), at("tab-run"));
    await page.keyboard.press("ArrowLeft");
    assert.deepEqual(await shown(), at("tab-plan"));
    await page.keyboard.press("Home");
    assert.deepEqual(await shown(), at("tab-run"));
    // A click is the same.
    await page.click("#tab-fwi");
    assert.deepEqual(await shown(), at("tab-fwi"));
  }),
);
