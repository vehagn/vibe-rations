// The browser's memory limit in the built page (web/dist), threaded: a run 7 MB under the
// limit the memory line shows sets up and steps, and one 3 MB over it is refused, the need
// and the limit told apart. The threaded build once ran out of memory setting up runs 50 MB
// under it, from holes a freed temporary left in WebAssembly's heap (web/tests/setup_heap.rs
// keeps set-up free of them). It takes 4 GiB in one browser, too much for CI's runners beside
// the other tests, so it runs only with WEB_E2E_HEAVY=1: `WEB_E2E_HEAVY=1 just web-e2e`,
// after a change to set-up or to the limit (`LIMIT` in web/src/lib.rs).

import assert from "node:assert/strict";
import { availableParallelism } from "node:os";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const skip = !process.env.WEB_E2E_HEAVY
  ? "set WEB_E2E_HEAVY=1 to run it: it takes 4 GiB"
  : availableParallelism() < 2 && "one core: the page runs the single-threaded build";
const SLOW = { timeout: 600_000, skip };

let browser, server;

before(async () => {
  if (skip) return;
  server = await lib.servePage();
  browser = await lib.playwright().chromium.launch();
});

after(async () => {
  await browser?.close();
  server?.server.closeAllConnections();
  server?.server.close();
});

/// A grid of `nx` × 400 × 303 nodes, 10 m apart, for a few steps: 3.87 GiB at 399, the
/// limit's 3.88 GiB less 7 MB, and 3.1 MiB over it at 400.
const sized = (nx) => `[grid]
points = [${nx}, 400, 303]
spacing = 10.0
[time]
duration = 0.03
[boundary]
pml_width = 4
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[source]]
position = [120.0, 100.0, 50.0]
explosion = 1e12
wavelet = { kind = "ricker", frequency = 20.0 }
[receivers]
components = ["vx", "vz"]
[[receivers.line]]
from = [60.0, 100.0, 0.0]
to = [180.0, 100.0, 0.0]
count = 5
`;

test("the threaded page sets up a run just under its limit, and refuses one just over it", SLOW, () =>
  lib.withPage(browser, server.url, "limit", { expectError: true }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, sized(399));
    await page.waitForFunction(() => /^Memory: 3\.87 GiB of the browser's 3\.88 GiB$/.test(document.querySelector("#memory summary").textContent));
    await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 300_000 });
    // A run this large has the threaded build (the first example, a small one, had not).
    assert.doesNotMatch(await page.textContent("#stat-threads"), /^1\b/, "the page runs one thread");
    assert.match(await page.textContent("#info"), /399 × 400 × 303 nodes/);
    await page.click("#tab-run");
    await page.click("#run");
    await lib.waitStep(page, 2, { timeout: 300_000 });
    await page.click("#run");
    mark = await lib.statusMark(page);
    await lib.applyConfig(page, sized(400));
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    assert.match(await page.textContent("#error"), /needs 3971\.1 MiB of memory, and a browser can give it at most 3968\.0 MiB/);
    assert.equal(await page.textContent("#memory summary"), "Memory: 3971.1 MiB, more than a browser can give (3968.0 MiB)");
    // Nothing broke: the solver sets the run up that fits again.
    mark = await lib.statusMark(page);
    await page.click("#revert");
    await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 300_000, error: true });
  }),
);
