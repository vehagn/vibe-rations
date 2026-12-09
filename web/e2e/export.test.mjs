// The section as files (M5): a PNG of the picture drawn again at twice the screen's pixels,
// with its title, colour scales and key around it, in 2D and in 3D; and a WebM of the replay,
// as Loop plays it, after which the page shows what it showed.

import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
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

/// Every text drawn on any canvas, the page's or one off it (an export's), in window.__drawn.
const logText = (page) =>
  page.addInitScript(() => {
    window.__drawn = [];
    const fillText = CanvasRenderingContext2D.prototype.fillText;
    CanvasRenderingContext2D.prototype.fillText = function (text, ...rest) {
      window.__drawn.push(String(text));
      return fillText.call(this, text, ...rest);
    };
  });

const withPage = (name, options, check) => lib.withPage(browser, server.url, name, { query: "?debug", prepare: logText, ...options }, check);

/// Sets `toml` up and runs it to the end, on the Run tab.
async function runToEnd(page, toml) {
  await lib.waitReady(page);
  let mark = await lib.statusMark(page);
  await lib.applyConfig(page, toml);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
  mark = await lib.statusMark(page);
  await page.click("#run");
  await lib.waitStatus(page, "Done", { since: mark, timeout: 180_000 });
}

/// Clicks `button` and gives back the file it downloads, {name, bytes}, kept in web/e2e/out/ as
/// `kept` to look at.
async function downloaded(page, button, kept) {
  const [file] = await Promise.all([page.waitForEvent("download", { timeout: 120_000 }), page.click(button)]);
  const bytes = readFileSync(await file.path());
  mkdirSync(lib.OUT, { recursive: true });
  writeFileSync(join(lib.OUT, kept), bytes);
  return { name: file.suggestedFilename(), bytes };
}

/// A PNG's width and height, from its header.
const pngSize = (bytes) => [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];

/// The section canvas's size in pixels and in CSS pixels, and the legend bar's two ends' colours.
const onScreen = (page) =>
  page.evaluate(() => {
    const canvas = document.querySelector("#section");
    const box = canvas.getBoundingClientRect();
    const bar = document.querySelector("#legend-bar").getContext("2d").getImageData(0, 0, 256, 1).data;
    return { pixels: [canvas.width, canvas.height], css: [box.width, box.height], ends: [[...bar.slice(0, 3)], [...bar.slice(255 * 4, 255 * 4 + 3)]] };
  });

/// Of the PNG `bytes`, the rows (from `from` down) holding a pixel within 12 of each colour in
/// `colours`, for each colour.
function rowsWith(page, bytes, colours, from) {
  return page.evaluate(
    async ([data, colours, from]) => {
      const image = await createImageBitmap(new Blob([new Uint8Array(data)], { type: "image/png" }));
      const canvas = new OffscreenCanvas(image.width, image.height);
      const ctx = canvas.getContext("2d");
      ctx.drawImage(image, 0, 0);
      const pixels = ctx.getImageData(0, 0, image.width, image.height).data;
      return colours.map(([r, g, b]) => {
        const rows = [];
        for (let y = from; y < image.height; y++) {
          for (let x = 0; x < image.width; x++) {
            const i = (y * image.width + x) * 4;
            if (Math.abs(pixels[i] - r) < 12 && Math.abs(pixels[i + 1] - g) < 12 && Math.abs(pixels[i + 2] - b) < 12) {
              rows.push(y);
              break;
            }
          }
        }
        return rows;
      });
    },
    [[...bytes], colours, from],
  );
}

test("the picture's PNG is drawn larger, with its title, colour scale and key, and the page as it was", SLOW, () =>
  withPage("export-png", {}, async (page) => {
    await runToEnd(page, fixture("explosion-2d.toml"));
    const before = await onScreen(page);
    const title = await page.textContent("#section-title");
    const ticks = await page.$$eval("#legend-ticks span", (s) => s.map((t) => t.textContent));
    const caption = await page.textContent("#legend-caption");
    await page.evaluate(() => (window.__drawn.length = 0));
    const png = await downloaded(page, "#download-section", "export.png");
    assert.match(png.name, /^vz_xz0_0*\d+\.png$/);
    const [width, height] = pngSize(png.bytes);
    // Twice the screen's pixels across, and the title, scale and key besides.
    assert.ok(width >= 2 * before.css[0], `${width} px across, the canvas ${before.css[0]}`);
    assert.ok(height > 2 * before.css[1] + 100, `${height} px down, the canvas ${before.css[1]}`);
    const drawn = await page.evaluate(() => window.__drawn);
    for (const text of [title, ...ticks, "source", "receivers"]) assert.ok(drawn.includes(text), `"${text}" isn't in the PNG`);
    assert.ok(drawn.some((t) => caption.startsWith(t)), "the scale's caption isn't in the PNG");
    // The colour scale's two ends, under the picture.
    const [low, high] = await rowsWith(page, png.bytes, before.ends, Math.round(height * 0.6));
    assert.ok(low.length > 10 && high.length > 10, `the scale's ends in ${low.length} and ${high.length} rows under the picture`);
    // And the page draws at the screen's pixels again.
    assert.deepEqual((await onScreen(page)).pixels, before.pixels);
  }),
);

test("a 3D view's PNG has its box drawn larger, and both of its scales", SLOW, () =>
  withPage("export-png-3d", {}, async (page) => {
    await runToEnd(page, fixture("golden.toml"));
    await page.click('label:has(> input[name="plane"][value="3d"])');
    await page.click('label:has(> input[name="show"][value="both"])');
    await lib.waitUntil(page, "|v| with the slices", () => !document.querySelector("#volume-legend").hidden && !document.querySelector("#section-legend").hidden);
    const before = await onScreen(page);
    const captions = await page.$$eval("#section-legend:not([hidden]) .caption, #volume-legend:not([hidden]) .caption", (c) => c.map((p) => p.textContent));
    assert.equal(captions.length, 2);
    await page.evaluate(() => (window.__drawn.length = 0));
    const png = await downloaded(page, "#download-section", "export-3d.png");
    assert.match(png.name, /^vz_3d_\d+_\d+_\d+_speed_0*\d+\.png$/);
    const [width, height] = pngSize(png.bytes);
    assert.ok(width >= 2 * before.css[0] && height > 2 * before.css[1] + 100, `${width} × ${height}`);
    const drawn = await page.evaluate(() => window.__drawn);
    for (const caption of captions) assert.ok(drawn.some((t) => caption.startsWith(t)), `"${caption}" isn't in the PNG`);
    // The box's axes are drawn again for the PNG, not copied: their names among the texts.
    assert.ok(drawn.includes("depth (m)") || drawn.some((t) => /depth/.test(t)), "no axis drawn for the PNG");
    assert.deepEqual((await onScreen(page)).pixels, before.pixels);
  }),
);

test("the replay's WebM plays the run through, and the page goes back to the picture it showed", SLOW, () =>
  withPage("export-webm", {}, async (page) => {
    await runToEnd(page, fixture("explosion-2d.toml"));
    assert.ok(await page.isVisible("#download-replay"), "no MediaRecorder here");
    assert.ok(await page.isEnabled("#download-replay"));
    // Back to a picture partway, which the page should show again afterwards.
    await page.fill("#scrub", "5");
    await page.dispatchEvent("#scrub", "input");
    const time = await page.textContent("#scrub-time");
    const webm = await downloaded(page, "#download-replay", "export.webm");
    assert.equal(webm.name, "vz_xz0_replay.webm");
    assert.ok(webm.bytes.length > 10_000, `${webm.bytes.length} bytes`);
    // EBML's magic number: a Matroska file, which WebM is.
    assert.deepEqual([...webm.bytes.subarray(0, 4)], [0x1a, 0x45, 0xdf, 0xa3]);
    await lib.waitUntil(page, "the button back", () => document.querySelector("#download-replay").textContent === "Replay (WebM)");
    assert.ok(await page.isEnabled("#download-replay"));
    assert.equal(await page.textContent("#scrub-time"), time);
    assert.equal(await page.inputValue("#scrub"), "5");
  }),
);
