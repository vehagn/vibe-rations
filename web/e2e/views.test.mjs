// The page's own pictures of the solver's values (M4): the section coloured on the GPU at the
// screen's resolution, its gain and colours changed without asking the solver, the value under
// the pointer, the same picture without WebGL2; the gather scaled and drawn on the page, and a
// trace plotted from it; and the traces the page downloads against the command line's, every
// component of tiny.toml and of golden.toml.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const tinyFile = fileURLToPath(new URL("fixtures/tiny.toml", import.meta.url));
const tiny = readFileSync(tinyFile, "utf8");
// The command line to compare with: VIBE_RATIONS_BIN, to try another build (one that adds
// --fma shows the golden test fails a change of rounding), or the release build here.
const binary = process.env.VIBE_RATIONS_BIN ?? fileURLToPath(new URL("../../target/release/vibe-rations", import.meta.url));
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

/// Sets up tiny.toml and runs it to step `step` and pauses, or to its end. On a busy machine
/// a picture can take long enough that the paced run is over by the time step `step` is seen:
/// it pauses only if it still runs, in one go in the page, so a click never runs it again.
async function runTiny(page, { step = null } = {}) {
  await lib.waitReady(page);
  let mark = await lib.statusMark(page);
  await lib.applyConfig(page, tiny);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
  mark = await lib.statusMark(page);
  await page.click("#run");
  if (step === null) return lib.waitStatus(page, "Done", { since: mark });
  await lib.waitStep(page, step);
  await page.evaluate(() => {
    const run = document.querySelector("#run");
    if (run.textContent === "Pause") run.click();
  });
  await lib.waitUntil(page, "Paused or Done", () => ["Paused", "Done"].includes(document.querySelector("#status").textContent));
}

/// What the page has posted to its solver, by type (the ?debug hook).
const posted = (page) => page.evaluate(() => ({ ...window.__vr.posted }));

/// A canvas's pixels, RGBA.
const pixels = (page, selector) =>
  page.$eval(selector, (canvas) => Array.from(canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data));

/// Where the section's picture is on the screen, in CSS pixels.
async function pictureBox(page) {
  // The picture inside its axes: the frame's colours start where the axes' margins end; the
  // readout's own box says where a node is, so this takes the canvas and its margins.
  return page.$eval("#section", (c) => {
    const r = c.getBoundingClientRect();
    return { x: r.left + 74, y: r.top + 10, width: r.width - 74 - 30, height: r.height - 10 - 42 };
  });
}

test("the section is drawn at the screen's resolution on the GPU, with a full scale", SLOW, () =>
  withPage("field-view-dpr", { context: { deviceScaleFactor: 2 } }, async (page) => {
    await runTiny(page, { step: 60 });
    assert.equal(await page.evaluate(() => window.__vr.renderer()), "webgl2");
    const [width, client] = await page.$eval("#section", (c) => [c.width, c.clientWidth]);
    assert.equal(width, Math.round(client * 2));
    // A screen's worth of colours: far more than the solver's 41 × 31 nodes would give.
    assert.ok((await lib.canvasColours(page, "#section")) > 500);
    assert.ok((await page.$$eval("#legend-ticks span", (s) => s.length)) >= 5, "the colour bar has fewer than 5 ticks");
  }),
);

test("the gain and the colour scheme recolour the section without asking the solver", SLOW, () =>
  withPage("field-view-gain", {}, async (page) => {
    await runTiny(page, { step: 60 });
    const asked = await posted(page);
    const before = await lib.canvasHash(page, "#section");
    const tick = await page.$eval("#legend-ticks span:last-child", (s) => s.textContent);
    await page.$eval("#gain", (g) => {
      g.value = "2";
      g.dispatchEvent(new Event("input", { bubbles: true }));
    });
    assert.notEqual(await lib.canvasHash(page, "#section"), before, "the gain changed no pixel");
    assert.notEqual(await page.$eval("#legend-ticks span:last-child", (s) => s.textContent), tick, "nor the scale");
    await page.emulateMedia({ colorScheme: "dark" });
    await lib.waitUntil(page, "the dark map", () => document.querySelector("#legend-bar").dataset.map === "dark");
    assert.ok((await lib.meanLuminance(page, "#section")) < 0.35);
    await lib.sleep(300);
    assert.deepEqual(await posted(page), asked, "the page asked the solver for something");
  }),
);

test("hovering the section reads out where, the value there and vp", SLOW, () =>
  withPage("field-view-readout", {}, async (page) => {
    await runTiny(page, { step: 60 });
    const box = await pictureBox(page);
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await lib.waitUntil(page, "the readout", () => !document.querySelector("#readout").hidden);
    const text = await page.$eval("#readout", (o) => o.innerText);
    assert.match(text, /^x = [\d.]+ m, depth = [\d.]+ m\nvz = −?[\d.]+ [num]?m\/s\nvp = 2000 m\/s$/);
    // The middle of a section 400 m across, through the source.
    const x = Number(/x = ([\d.]+) m/.exec(text)[1]);
    assert.ok(Math.abs(x - 200) < 10, `x = ${x}`);
    // It moves with the pointer, and leaves with it.
    await page.mouse.move(box.x + box.width * 0.1, box.y + box.height * 0.9);
    assert.notEqual(await page.$eval("#readout", (o) => o.innerText), text);
    await page.mouse.move(5, 5);
    assert.ok(await page.isHidden("#readout"));
  }),
);

test("without WebGL2 the page colours sections itself, and they look the same", SLOW, async () => {
  // Both at the run's end, which is the same in both: the GPU's picture is bilinear at every
  // screen pixel, the CPU's at about 600 pixels across and smoothed up, from the same colours.
  const shots = {};
  for (const [kind, query] of [
    ["webgl2", "?debug"],
    ["cpu", "?debug&gl=0"],
  ]) {
    await withPage(`field-view-${kind}`, { query }, async (page) => {
      await runTiny(page);
      assert.equal(await page.evaluate(() => window.__vr.renderer()), kind);
      shots[kind] = await pixels(page, "#section");
    });
  }
  const [a, b] = [shots.webgl2, shots.cpu];
  assert.equal(a.length, b.length);
  let sum = 0;
  for (let i = 0; i < a.length; i++) sum += Math.abs(a[i] - b[i]);
  const mean = sum / a.length;
  assert.ok(mean < 2, `the pictures differ by ${mean.toFixed(2)} of 255 on average`);
});

test("the gather is drawn on the page: by offset, as wiggles, and a click plots a trace", SLOW, () =>
  withPage("gather-views", {}, async (page) => {
    await runTiny(page);
    const asked = await posted(page);
    const image = await lib.canvasHash(page, "#gather");
    await page.click('label:has(> input[name="gather-mode"][value="wiggle"])');
    assert.notEqual(await lib.canvasHash(page, "#gather"), image);
    // Wiggles have no colour scale; colours under true amplitude have one in m/s.
    assert.ok(await page.isHidden("#gather-legend"));
    await page.click('label:has(> input[name="gather-mode"][value="image"])');
    await page.selectOption("#gather-scale", "true");
    assert.match(await page.textContent("#gather-legend-ticks"), /m\/s/);
    assert.match(await page.textContent("#gather-title"), /true amplitude/);
    // The middle receiver of 25 along x from 80 to 320 m is at the source's x: offset 0.
    const box = await page.$eval("#gather", (c) => {
      const r = c.getBoundingClientRect();
      return { x: r.left, y: r.top, width: r.width, height: r.height };
    });
    await page.mouse.click(box.x + 74 + (box.width - 74 - 30) / 2, box.y + box.height / 2);
    await lib.waitUntil(page, "the trace", () => !document.querySelector("#trace-panel").hidden);
    assert.equal(await page.textContent("#trace-title"), "Receiver 13 at offset 0 m: vz");
    assert.ok((await lib.canvasColours(page, "#trace")) > 2, "no trace drawn");
    await page.click("#trace-close");
    assert.ok(await page.isHidden("#trace-panel"));
    assert.deepEqual(await posted(page), asked, "the page asked the solver for something");
  }),
);

// The golden test (decision D6): tiny.toml, and golden.toml, which touches what could tell the
// two builds apart (3D, two layers meeting between nodes, a free surface, an explosion and a
// force, receivers between nodes, velocities and pressure), run on the page's WebAssembly on
// one thread against `vibe-rations run` here, every component the run records.
//
// The tolerance is a share of each component's largest magnitude. Measured: 0, bit for bit,
// in every component of both (IEEE single precision either way, the page's SIMD128 or plain
// loops against AVX2, the wavelets and the time-dispersion filter from the same Rust). A
// little above that, about a float's last bit of the largest, so that a last bit of a sine
// changed between the two builds doesn't fail it, while a change of rounding alone does: a
// run here with fused multiply-adds (--fma) was 1.0e-6 (tiny's vx) to 4.6e-6 (golden's vy)
// off, let alone a step out of place or a filter left out.
const GOLDEN_TOLERANCE = 1e-7;

for (const fixture of ["tiny.toml", "golden.toml"]) {
  test(`${fixture}'s traces on the page are the command line's, every component`, SLOW, async (t) => {
    if (!existsSync(binary)) return t.skip("no target/release/vibe-rations: cargo build --release");
    const path = fileURLToPath(new URL(`fixtures/${fixture}`, import.meta.url));
    const out = mkdtempSync(join(tmpdir(), "vr-golden-"));
    try {
      execFileSync(binary, ["run", path, "--out", out, "-q"], { stdio: "ignore" });
      const { components } = JSON.parse(readFileSync(join(out, "run.json"), "utf8"));
      assert.ok(components.length > 0);
      await withPage(`golden-${fixture.replace(".toml", "")}`, { query: "?debug&threads=1" }, async (page) => {
        await lib.waitReady(page);
        let mark = await lib.statusMark(page);
        await lib.applyConfig(page, readFileSync(path, "utf8"));
        await lib.waitStatus(page, "Ready to run", { since: mark });
        await page.click("#tab-run");
        mark = await lib.statusMark(page);
        await page.click("#run");
        await lib.waitStatus(page, "Done", { since: mark, timeout: 180_000 });
        assert.equal(await page.textContent("#stat-threads"), "1");
        for (const component of components) {
          await page.selectOption("#gather-component", component);
          const [download] = await Promise.all([page.waitForEvent("download"), page.click("#download-traces")]);
          assert.equal(download.suggestedFilename(), `${component}.npy`);
          const ours = npy(readFileSync(await download.path()));
          const native = npy(readFileSync(join(out, `${component}.npy`)));
          assert.deepEqual(ours.shape, native.shape, component);
          let [peak, worst, differ] = [0, 0, 0];
          for (let i = 0; i < native.values.length; i++) {
            const d = Math.abs(ours.values[i] - native.values[i]);
            peak = Math.max(peak, Math.abs(native.values[i]));
            worst = Math.max(worst, Number.isNaN(d) ? Infinity : d);
            if (d !== 0) differ += 1;
          }
          assert.ok(peak > 0, `${fixture} ${component}: the command line's traces are all zero`);
          assert.ok(
            worst <= GOLDEN_TOLERANCE * peak,
            `${fixture} ${component}: the page's traces are ${worst / peak} of the peak from the command line's`,
          );
          t.diagnostic(`${component}: ${worst / peak} of the peak, ${differ} of ${native.values.length} samples differ`);
        }
      });
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  });
}

/// A float32 .npy file's shape and values (version 1, little-endian, C order).
function npy(bytes) {
  const length = bytes.readUInt16LE(8);
  const header = bytes.subarray(10, 10 + length).toString("latin1");
  assert.match(header, /'descr': '<f4'/);
  const shape = /'shape': \(([^)]*)\)/.exec(header)[1].split(",").filter((s) => s.trim()).map(Number);
  const body = bytes.subarray(10 + length);
  return { shape, values: new Float32Array(body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength)) };
}
