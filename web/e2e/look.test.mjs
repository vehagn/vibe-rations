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

/// How much of the section's picture lies under an element: the share of the canvas's pixels
/// under its box that are opaque (the picture is; the margins around it, but for the axes'
/// labels, aren't).
const pictureUnder = (page, selector) =>
  page.evaluate((selector) => {
    const canvas = document.querySelector("#section");
    const c = canvas.getBoundingClientRect();
    const e = document.querySelector(selector).getBoundingClientRect();
    const scale = canvas.width / c.width;
    const x = Math.max(0, Math.round((e.left - c.left) * scale));
    const y = Math.max(0, Math.round((e.top - c.top) * scale));
    const w = Math.min(canvas.width - x, Math.round(e.width * scale));
    const h = Math.min(canvas.height - y, Math.round(e.height * scale));
    const { data } = canvas.getContext("2d").getImageData(x, y, w, h);
    let opaque = 0;
    for (let i = 3; i < data.length; i += 4) opaque += data[i] === 255;
    return opaque / (data.length / 4);
  }, selector);

test("the play button is over the picture before the first step, and off it when paused", SLOW, () =>
  withPage("play-paused", {}, async (page) => {
    await lib.waitReady(page);
    // Ready: the big button in the middle says what to do.
    assert.ok(await page.isVisible("#play-overlay"));
    const ready = await pictureUnder(page, "#play-overlay");
    assert.ok(ready > 0.9, `the play button is over ${(100 * ready).toFixed(0)}% picture before the run`);
    // Paused, the picture is what one paused for: the button keeps to the margin.
    const mark = await lib.statusMark(page);
    await page.click("#play-overlay");
    await lib.waitStep(page, 100);
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    assert.ok(await page.isVisible("#play-overlay"));
    assert.equal(await page.getAttribute("#play-overlay", "aria-label"), "Resume");
    const paused = await pictureUnder(page, "#play-overlay");
    assert.ok(paused < 0.05, `the paused run's play button covers ${(100 * paused).toFixed(0)}% picture`);
    // Still inside the figure, and it resumes.
    const [button, stage] = await Promise.all([box(page, "#play-overlay"), box(page, ".stage")]);
    assert.ok(button.left >= stage.left && button.bottom <= stage.bottom, "the play button is outside the picture's frame");
    await page.click("#play-overlay");
    await lib.waitStatus(page, "Running", { since: mark });
  }),
);
