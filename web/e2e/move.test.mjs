// "Click moves the source" (M5): a mode in which a click on the picture puts the nearest
// source there, on the nearest node clear of the absorbing layers, writes it into the
// configuration and sets the run up again; on a plane and on the 3D view's slices.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const fixture = (name) => readFileSync(fileURLToPath(new URL(`fixtures/${name}`, import.meta.url)), "utf8");
const SLOW = { timeout: 300_000 };

let server;
let browser;

before(async () => {
  server = await lib.servePage();
  browser = await chromium.launch();
});

after(async () => {
  await browser?.close();
  server?.server.closeAllConnections();
  server?.server.close();
});

const withPage = (name, options, check) => lib.withPage(browser, server.url, name, { query: "?debug", ...options }, check);

/// Sets `toml` up, not run, on the Run tab.
async function setUp(page, toml) {
  await lib.waitReady(page);
  const mark = await lib.statusMark(page);
  await lib.applyConfig(page, toml);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
}

/// The sources' positions as the configuration in the editor has them.
const positions = async (page) =>
  [...(await page.inputValue("#editor")).matchAll(/^position = \[([^\]]+)\]/gm)].map((m) => m[1].split(",").map(Number));

/// Where (u, v) of the picture's width and height is in the window, scrolled into view.
async function pointAt(page, u, v) {
  const box = await page.evaluate(() => {
    // Checking the mode's box may have scrolled the picture out of the window.
    document.querySelector("#section").scrollIntoView({ block: "center" });
    const canvas = document.querySelector("#section").getBoundingClientRect();
    // The 3D view's box fills the canvas: it has no picture rectangle of its own.
    const picture = window.__vr.picture() ?? { left: 0, top: 0, width: canvas.width, height: canvas.height };
    return { left: canvas.left + picture.left, top: canvas.top + picture.top, width: picture.width, height: picture.height };
  });
  return [box.left + u * box.width, box.top + v * box.height];
}

/// Clicks the picture at (u, v) of its width and height and waits for the run set up again.
async function clickAt(page, u, v) {
  const point = await pointAt(page, u, v);
  const mark = await lib.statusMark(page);
  await page.mouse.click(...point);
  await lib.waitStatus(page, "Ready to run", { since: mark });
}

test("on a plane, a click moves the source to the node under it, clear of the layers", SLOW, () =>
  withPage("move-source-2d", {}, async (page) => {
    await setUp(page, fixture("explosion-2d.toml"));
    assert.ok(await page.isEnabled("#move-source"));
    assert.ok(await page.isHidden("#move-hint"));
    // Off, a click does nothing (away from the middle, where the play button would start
    // the run, and so set it up again after the next click).
    const loads = await page.evaluate(() => window.__vr.posted.load);
    await page.mouse.click(...(await pointAt(page, 0.25, 0.6)));
    await lib.sleep(300);
    assert.equal(await page.evaluate(() => window.__vr.posted.load), loads);
    assert.deepEqual(await positions(page), [[800, 0, 300]]);

    await page.check("#move-source");
    assert.ok(await page.isVisible("#move-hint"));
    assert.match(await page.textContent("#move-hint"), /^Click the picture to move the nearest source there/);
    assert.equal(await page.getAttribute("#section", "data-mode"), "source");
    // 1600 × 1000 m on 10 m nodes: a quarter across and three fifths down is (400, 600).
    await clickAt(page, 0.25, 0.6);
    assert.deepEqual(await positions(page), [[400, 0, 600]]);
    assert.equal(await page.evaluate(() => window.__vr.posted.load), loads + 1);
    // Into the left and bottom layers (15 nodes): onto their inner edges. The free surface
    // has none.
    await clickAt(page, 0.02, 0.99);
    assert.deepEqual(await positions(page), [[150, 0, 850]]);
    await clickAt(page, 0.5, 0.001);
    assert.deepEqual(await positions(page), [[800, 0, 0]]);
    // The mode stays on for the next run, and off it goes.
    assert.ok(await page.isChecked("#move-source"));
    await page.uncheck("#move-source");
    assert.ok(await page.isHidden("#move-hint"));
    assert.equal(await page.getAttribute("#section", "data-mode"), "");
  }),
);

test("in 3D, a click on a slice moves the nearest source there, and the slices go through it", SLOW, () =>
  withPage("move-source-3d", {}, async (page) => {
    await setUp(page, fixture("golden.toml"));
    await page.click('label:has(> input[name="plane"][value="3d"])');
    await lib.waitUntil(page, "the box", () => document.querySelector("#section").tabIndex === 0);
    await page.check("#move-source");
    assert.match(await page.textContent("#move-hint"), /^Click a slice to move the nearest source there/);
    assert.ok(await page.isHidden("#box-hint"));
    const before = await positions(page);
    // Below the play button, on the slice across y (golden.toml's box turned as it starts).
    await clickAt(page, 0.4, 0.7);
    const after = await positions(page);
    const moved = after.map((p, i) => p.some((m, a) => m !== before[i][a]));
    assert.equal(moved.filter(Boolean).length, 1, `${JSON.stringify(before)} → ${JSON.stringify(after)}`);
    const source = after[moved.indexOf(true)];
    for (const m of source) assert.equal(m % 10, 0, `${source} isn't on the nodes`);
    // Clear of the 10-node layers of a 41 × 29 × 29 grid (the top is a free surface).
    assert.ok(source[0] >= 100 && source[0] <= 300 && source[1] >= 100 && source[1] <= 180 && source[2] <= 180, `${source}`);
    // Set up again, the slices go through the first source.
    const at = await Promise.all(["x", "y", "z"].map((a) => page.inputValue(`#at-${a}`)));
    assert.deepEqual(at.map(Number), after[0].map((m) => Math.round(m / 10)));
  }),
);
