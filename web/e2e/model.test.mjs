// The model view (M5): the section's Picture shows the wavefield, the model itself in viridis
// with its interfaces outlined and the absorbing layers' edges dashed, or the wavefield with
// the interfaces outlined; in 2D and on a 3D view's slices, on the GPU or the page's CPU, with
// nothing asked of the solver but slices where |v| alone was shown.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const fixture = (name) => readFileSync(fileURLToPath(new URL(`fixtures/${name}`, import.meta.url)), "utf8");
const twoLayers = fixture("two-layers-2d.toml");
const golden = fixture("golden.toml");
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

const pick = (page, name, value) => page.click(`label:has(> input[name="${name}"][value="${value}"])`);
const posted = (page) => page.evaluate(() => ({ ...window.__vr.posted }));

/// The colours down the section's picture at `across` of its width (clear of the source, in
/// the middle) and `offset` device pixels on, [r, g, b] a device pixel, from its top to its
/// bottom.
function column(page, across = 0.3, offset = 0) {
  return page.evaluate(([across, offset]) => {
    const box = window.__vr.picture();
    const canvas = document.querySelector("#section");
    const dpr = canvas.width / canvas.clientWidth;
    const x = Math.round((box.left + box.width * across) * dpr) + offset;
    const [top, bottom] = [Math.round(box.top * dpr), Math.round((box.top + box.height) * dpr)];
    const { data } = canvas.getContext("2d").getImageData(x, top, 1, bottom - top);
    const rows = [];
    for (let i = 0; i < data.length; i += 4) rows.push([data[i], data[i + 1], data[i + 2]]);
    return rows;
  }, [across, offset]);
}

const luminance = ([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
/// Grey: the outline's ink on its halo; viridis has no colour this close to grey.
const neutral = ([r, g, b]) => Math.max(r, g, b) - Math.min(r, g, b) < 30;

test("the model view draws the model in viridis, its interface and the layers' edges outlined", SLOW, () =>
  withPage("model-view-2d", {}, async (page) => {
    await setUp(page, twoLayers);
    const asked = await posted(page);
    await pick(page, "picture", "model");
    assert.ok(await page.isHidden("#field-field"), "the field's choice is the wavefield's");
    assert.ok(await page.isVisible("#parameter-field"));
    assert.match(await page.textContent("#section-title"), /P-wave speed \(vp\) on the x–z plane/);
    assert.equal(await page.textContent("#legend-caption"), "vp: P-wave speed, over the whole model's range");
    const ticks = await page.$$eval("#legend-ticks span", (s) => s.map((t) => t.textContent));
    assert.equal(ticks.length, 3);
    for (const t of ticks) assert.match(t, /^\d+ m\/s$/);
    const key = await page.$eval("#key", (k) => k.textContent);
    assert.match(key, /interfaces/);
    assert.match(key, /absorbing layers' edge/);
    assert.doesNotMatch(key, /faster rock/, "no shade under the model");
    // Down the picture: slow rock (viridis's dark end) over fast (its light end), the interface
    // at 200 m, on a node (so averaged there, the contrast being large), drawn grey half a node
    // above or below it, and nothing grey in either layer but the bottom layer's dashed edge,
    // 75 m up (looked for along ten columns, since a column may fall in a gap of the dashes).
    const down = await column(page);
    const at = (z) => down[Math.round((z / 400) * (down.length - 1))];
    assert.ok(luminance(at(100)) < 60 && luminance(at(300)) > 150, `${at(100)} over ${at(300)}`);
    const rows = (from, to, of = down) => of.slice(Math.round((from / 400) * of.length), Math.round((to / 400) * of.length));
    assert.ok(rows(190, 210).some(neutral), "no line at the interface");
    assert.ok(!rows(40, 160).some(neutral) && !rows(230, 300).some(neutral), "a line inside a layer");
    const columns = await Promise.all([...Array(10).keys()].map((k) => column(page, 0.3, k)));
    assert.ok(columns.some((c) => rows(315, 335, c).some(neutral)), "no dashed edge of the bottom layer");
    // Another parameter: other values, the same lines.
    const vp = await lib.canvasHash(page, "#section");
    await pick(page, "model-parameter", "rho");
    assert.notEqual(await lib.canvasHash(page, "#section"), vp);
    assert.match(await page.textContent("#legend-caption"), /^ρ: density/);
    assert.match(await page.textContent("#legend-ticks"), /kg\/m³/);
    // The readout gives the model at the node: all three of it.
    const box = await page.evaluate(() => {
      // Choosing a parameter may have scrolled the picture partly out of the window.
      document.querySelector("#section").scrollIntoView({ block: "center" });
      const b = window.__vr.picture();
      const r = document.querySelector("#section").getBoundingClientRect();
      return { x: r.left + b.left, y: r.top + b.top, width: b.width, height: b.height };
    });
    await page.mouse.move(box.x + box.width / 2, box.y + box.height * 0.25);
    await lib.waitUntil(page, "the readout", () => !document.querySelector("#readout").hidden);
    assert.match(await page.$eval("#readout", (o) => o.innerText), /\nvp = 2000 m\/s\nvs = 1000 m\/s\nρ = 2000 kg\/m³$/);
    // Both: the wavefield over its shade again, the interface outlined, the field's choice back.
    await pick(page, "picture", "both");
    assert.ok(await page.isVisible("#field-field"));
    assert.match(await page.$eval("#key", (k) => k.textContent), /faster rock.*interfaces/);
    assert.doesNotMatch(await page.$eval("#key", (k) => k.textContent), /absorbing layers' edge/);
    assert.match(await page.textContent("#section-title"), /interfaces outlined/);
    // None of it asked the solver for anything.
    assert.deepEqual(await posted(page), asked);
  }),
);

test("without WebGL2 the model looks as it does with it", SLOW, async () => {
  const shots = {};
  for (const [kind, query] of [
    ["webgl2", "?debug"],
    ["cpu", "?debug&gl=0"],
  ]) {
    await withPage(`model-view-${kind}`, { query }, async (page) => {
      await setUp(page, twoLayers);
      await pick(page, "picture", "model");
      await pick(page, "model-parameter", "vs");
      assert.equal(await page.evaluate(() => window.__vr.renderer()), kind);
      shots[kind] = await column(page);
    });
  }
  const [a, b] = [shots.webgl2.flat(), shots.cpu.flat()];
  assert.equal(a.length, b.length);
  let sum = 0;
  for (let i = 0; i < a.length; i++) sum += Math.abs(a[i] - b[i]);
  const mean = sum / a.length;
  assert.ok(mean < 4, `the pictures differ by ${mean.toFixed(2)} of 255 on average`);
});

test("in 3D the model is on the slices, which the solver sends where |v| alone was shown", SLOW, () =>
  withPage("model-view-3d", {}, async (page) => {
    await setUp(page, golden);
    await pick(page, "plane", "3d");
    await pick(page, "show", "volume");
    // A wavefield for |v| to show.
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    await lib.waitUntil(page, "|v| alone", () => !document.querySelector("#volume-legend").hidden && document.querySelector("#section-legend").hidden);
    const views = (await posted(page)).view;
    await pick(page, "picture", "model");
    assert.ok(await page.isHidden("#box-show-field"), "nothing but slices to show the model on");
    assert.ok(await page.isVisible("#slice-sliders"));
    await lib.waitUntil(page, "the model's slices", () => document.querySelector("#legend-caption").textContent.startsWith("vp:"));
    assert.ok(await page.isHidden("#volume-legend"));
    assert.match(await page.$eval("#key", (k) => k.textContent), /interfaces/);
    assert.match(await page.textContent("#section-title"), /P-wave speed \(vp\) on slices through/);
    assert.ok((await lib.canvasColours(page, "#section")) > 20);
    assert.equal((await posted(page)).view, views + 1, "the slices asked for once");
    // Back to the wavefield: |v| alone again, as the view had it.
    await pick(page, "picture", "wavefield");
    await lib.waitUntil(page, "|v| again", () => !document.querySelector("#volume-legend").hidden);
    assert.equal((await posted(page)).view, views + 2);
    // Turning to Both with slices shown asks for nothing new.
    await pick(page, "show", "slices");
    const now = (await posted(page)).view;
    await pick(page, "picture", "both");
    await pick(page, "picture", "model");
    assert.equal((await posted(page)).view, now);
  }),
);
