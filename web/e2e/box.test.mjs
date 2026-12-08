// The 3D view: a 3D run's three slices in a box the page turns, coloured as a section is, on
// one scale; turning it asks the solver for nothing; a click on a slice moves the other two
// through that point; the readout says where in 3D; the replay keeps the slices; and the view
// is offered only where it can be drawn.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const tiny = readFileSync(fileURLToPath(new URL("fixtures/tiny.toml", import.meta.url)), "utf8");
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

/// What the page has posted to its solver, by type (the ?debug hook).
const posted = (page) => page.evaluate(() => ({ ...window.__vr.posted }));

/// The section canvas's box on the screen, scrolled into view.
async function canvasBox(page) {
  await page.locator("#section").scrollIntoViewIfNeeded();
  return page.$eval("#section", (c) => {
    const r = c.getBoundingClientRect();
    return { x: r.left, y: r.top, width: r.width, height: r.height };
  });
}

/// The slices' positions as the sidebar says them: "x 200 m", "y 200 m", "depth 100 m".
const sliders = (page) => page.$$eval("#slices-field output", (os) => os.map((o) => o.textContent));

/// How many of the section's pixels are strongly red or blue: the wavefield's colours.
const coloured = (page) =>
  page.$eval("#section", (c) => {
    const { data } = c.getContext("2d").getImageData(0, 0, c.width, c.height);
    let n = 0;
    for (let i = 0; i < data.length; i += 4) {
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      if ((r > 180 && g < 120 && b < 120) || (b > 180 && r < 120 && g < 120)) n += 1;
    }
    return n;
  });

/// Sets tiny.toml up in the 3D view, runs it to step `step` and pauses (only if it still runs,
/// in one go in the page), and waits for the picture of the step it stopped at.
async function tinyIn3d(page, { step = 60 } = {}) {
  await lib.waitReady(page);
  let mark = await lib.statusMark(page);
  await lib.applyConfig(page, tiny);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
  await page.click('label:has(> input[name="plane"][value="3d"])');
  await lib.waitUntil(page, "the 3D view", () => / on slices through /.test(document.querySelector("#section-title").textContent));
  mark = await lib.statusMark(page);
  await page.click("#run");
  await lib.waitStep(page, step);
  await page.evaluate(() => {
    const run = document.querySelector("#run");
    if (run.textContent === "Pause") run.click();
  });
  await lib.waitUntil(page, "Paused or Done", () => ["Paused", "Done"].includes(document.querySelector("#status").textContent));
  await lib.sleep(200);
}

test("a 3D run's three slices are drawn in a box through the source, and turning it asks the solver nothing", SLOW, () =>
  withPage("box-turn", {}, async (page) => {
    await tinyIn3d(page);
    assert.equal(await page.evaluate(() => window.__vr.renderer()), "webgl2");
    // tiny.toml's source is at (200, 200, 100) m on a 10 m grid: node (20, 20, 10).
    assert.match(await page.textContent("#section-title"), /on slices through x = 200 m, y = 200 m, depth 100 m$/);
    assert.deepEqual(await sliders(page), ["x 200 m", "y 200 m", "depth 100 m"]);
    assert.ok(await page.isVisible("#box-hint"));
    assert.ok(await page.isHidden("#position-field"));
    // The wavefield, red and blue, on the slices.
    assert.ok((await coloured(page)) > 500, "the slices show no wavefield");
    // A drag turns the box: other pixels, and no message to the solver.
    const asked = await posted(page);
    const start = await lib.canvasHash(page, "#section");
    const box = await canvasBox(page);
    const [cx, cy] = [box.x + box.width / 2, box.y + box.height / 2];
    await page.mouse.move(cx, cy);
    await page.mouse.down();
    await page.mouse.move(cx + 150, cy + 40, { steps: 6 });
    await page.mouse.up();
    await lib.sleep(150);
    const turned = await lib.canvasHash(page, "#section");
    assert.notEqual(turned, start, "the drag didn't turn the box");
    assert.deepEqual(await sliders(page), ["x 200 m", "y 200 m", "depth 100 m"], "the drag moved the slices");
    // The arrow keys turn it too; a double-click sets it back as it was.
    await page.focus("#section");
    await page.keyboard.press("ArrowLeft");
    await lib.sleep(100);
    assert.notEqual(await lib.canvasHash(page, "#section"), turned);
    await page.dblclick("#section", { position: { x: 5, y: 5 } });
    await lib.sleep(100);
    assert.equal(await lib.canvasHash(page, "#section"), start, "a double-click didn't set the box back");
    assert.deepEqual(await posted(page), asked, "turning the box asked the solver for something");
    // The gain recolours the slices here too, without asking.
    await page.$eval("#gain", (g) => {
      g.value = "2";
      g.dispatchEvent(new Event("input", { bubbles: true }));
    });
    assert.notEqual(await lib.canvasHash(page, "#section"), start, "the gain changed no pixel");
    assert.deepEqual(await posted(page), asked);
  }),
);

test("a click on a slice moves the other two through that point; the readout says where in 3D", SLOW, () =>
  withPage("box-click", {}, async (page) => {
    await tinyIn3d(page);
    const box = await canvasBox(page);
    // From the start the camera looks from in front, left and above: the middle of the picture
    // is on a slice, near where all three meet.
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await lib.waitUntil(page, "the readout", () => !document.querySelector("#readout").hidden);
    const text = await page.$eval("#readout", (o) => o.innerText);
    assert.match(text, /^x = [\d.]+ m, y = [\d.]+ m, depth = [\d.]+ m\nvz = −?[\d.]+(e-\d+)? [pnµm]?m\/s\nvp = 2000 m\/s$/);
    // Away from the box, none.
    await page.mouse.move(box.x + 3, box.y + 3);
    assert.ok(await page.isHidden("#readout"));
    // A click on a slice moves the other two to the point clicked, at the nearest nodes: where
    // the readout says the point is, each axis to its nearest 10 m (the slice clicked is there
    // already along its own).
    const views = (await posted(page)).view;
    const picture = await lib.canvasHash(page, "#section");
    const [px, py] = [box.x + box.width * 0.42, box.y + box.height * 0.62];
    await page.mouse.move(px, py);
    await lib.waitUntil(page, "the readout", () => !document.querySelector("#readout").hidden);
    const where = /^x = ([\d.]+) m, y = ([\d.]+) m, depth = ([\d.]+) m/.exec(await page.$eval("#readout", (o) => o.innerText)).slice(1).map(Number);
    const expected = where.map((m, a) => `${["x", "y", "depth"][a]} ${Math.round(m / 10) * 10} m`);
    await page.mouse.click(px, py);
    await lib.waitUntil(page, "the slices moved", (e) => JSON.stringify([...document.querySelectorAll("#slices-field output")].map((o) => o.textContent)) === e, JSON.stringify(expected));
    assert.equal((await posted(page)).view, views + 1, "one view asked for");
    // The title says what the picture is of, once the solver has sent it.
    const [ax, ay, az] = expected.map((e) => e.split(" ").slice(1).join(" "));
    const title = `through x = ${ax}, y = ${ay}, depth ${az}`;
    await lib.waitUntil(page, title, (t) => document.querySelector("#section-title").textContent.endsWith(t), title);
    // The solver sends the new slices, and the picture is of them.
    await lib.sleep(500);
    assert.notEqual(await lib.canvasHash(page, "#section"), picture, "no picture of the new slices");
  }),
);

test("the replay keeps the slices: scrubbing back shows the box as it was then", SLOW, () =>
  withPage("box-replay", {}, async (page) => {
    await tinyIn3d(page, { step: 80 });
    const now = await lib.canvasHash(page, "#section");
    const time = await page.textContent("#section-time");
    await page.$eval("#scrub", (s) => {
      s.value = String(Math.floor(Number(s.max) / 3));
      s.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await lib.waitUntil(page, "an earlier picture", (t) => document.querySelector("#section-time").textContent !== t, time);
    assert.notEqual(await lib.canvasHash(page, "#section"), now);
    assert.match(await page.textContent("#section-title"), / on slices through /);
  }),
);

test("the 3D view is offered for 3D runs where WebGL2 is, and not otherwise", SLOW, async () => {
  await withPage("box-offered-2d", {}, async (page) => {
    // The first example is 2D: one plane, no box.
    await lib.waitReady(page);
    assert.ok(await page.isHidden("#planes"));
    assert.ok(await page.isVisible("#plane-2d"));
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    assert.ok(await page.isVisible("#plane-3d"));
  });
  await withPage("box-offered-cpu", { query: "?debug&gl=0" }, async (page) => {
    await lib.waitReady(page);
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.equal(await page.evaluate(() => window.__vr.renderer()), "cpu");
    await page.click("#tab-run");
    assert.ok(await page.isHidden("#plane-3d"), "a box offered without WebGL2");
    assert.ok(await page.isVisible('label:has(> input[name="plane"][value="xy"])'));
  });
});
