// The built page (web/dist) as it looks, measured rather than eyed: what a first screen shows,
// where the controls sit against the pictures they belong to, the contrast of the marks drawn
// on a section, the axes' labels against each other, and touch targets. `just web-e2e` runs it
// with the others; web/e2e/out/ gets a screenshot of each state (look-*.png).

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const tiny = await readFile(new URL("fixtures/tiny.toml", import.meta.url), "utf8");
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

const withPage = (name, options, check) => lib.withPage(browser, server.url, `look-${name}`, options, check);

/// An element's box on the page (from its top, scrolled or not).
const box = (page, selector) =>
  page.$eval(selector, (e) => {
    const r = e.getBoundingClientRect();
    return { left: r.left, right: r.right, top: r.top + scrollY, bottom: r.bottom + scrollY, width: r.width, height: r.height };
  });

/// Sets tiny.toml up, runs it to step 40 and pauses it.
async function pausedTiny(page) {
  await lib.waitReady(page);
  const mark = await lib.statusMark(page);
  await lib.applyConfig(page, tiny);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
  await page.click("#run");
  await lib.waitStep(page, 40);
  await page.click("#run");
  await lib.waitStatus(page, "Paused", { since: mark });
}

test("the replay's controls sit under the picture's scale and key, in no colour of the data's", SLOW, () =>
  withPage("replay-place", {}, async (page) => {
    await pausedTiny(page);
    assert.ok(await page.isVisible("#replay"));
    // The picture, its scale and its key are one unit; the replay comes after them, not
    // between the picture and its scale.
    const [replay, legend, key] = await Promise.all(["#replay", "#section-legend", "#key"].map((s) => box(page, s)));
    assert.ok(replay.top >= legend.bottom && replay.top >= key.bottom, `the replay (top ${replay.top}) is above the scale or key (${legend.bottom}, ${key.bottom})`);
    // A red bar beside a blue–red colour bar reads as part of it: the scrubber is in ink.
    const [accent, red] = await page.evaluate(() => {
      const colour = (value) => {
        const probe = document.createElement("i");
        probe.style.color = value;
        document.body.append(probe);
        const c = getComputedStyle(probe).color;
        probe.remove();
        return c;
      };
      return [colour(getComputedStyle(document.querySelector("#scrub")).accentColor), colour("var(--accent)")];
    });
    assert.notEqual(accent, red, "the scrubber is drawn in the data's red");
  }),
);
