// The run's energy (M5): the largest velocity anywhere, plotted over the run under its numbers,
// says nothing of a run that fades as it should, and flags one that grows once its sources are
// quiet, before the solver stops it, and when it does.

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

/// Sets `toml` up and runs it from the Run tab; the status mark from before Run.
async function run(page, toml) {
  await lib.waitReady(page);
  let mark = await lib.statusMark(page);
  await lib.applyConfig(page, toml);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
  mark = await lib.statusMark(page);
  await page.click("#run");
  return mark;
}

/// The sparkline's pixels in `css`'s colour (a custom property of the page's), within 40 of
/// 255 in each channel, and those drawn at all.
function sparkPixels(page, css) {
  return page.evaluate((css) => {
    const canvas = document.querySelector("#energy");
    const probe = document.createElement("canvas").getContext("2d");
    probe.fillStyle = getComputedStyle(document.documentElement).getPropertyValue(css).trim();
    probe.fillRect(0, 0, 1, 1);
    const [r, g, b] = probe.getImageData(0, 0, 1, 1).data;
    const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
    let [inColour, drawn] = [0, 0];
    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] < 200) continue;
      drawn += 1;
      if (Math.abs(data[i] - r) < 40 && Math.abs(data[i + 1] - g) < 40 && Math.abs(data[i + 2] - b) < 40) inColour += 1;
    }
    return { inColour, drawn };
  }, css);
}

test("a run that fades as it should is plotted and not flagged", SLOW, () =>
  withPage("energy-stable", {}, async (page) => {
    assert.equal(await page.textContent("#stat-peak"), "–");
    const mark = await run(page, fixture("explosion-2d.toml"));
    await lib.waitStatus(page, "Done", { since: mark });
    assert.match(await page.textContent("#stat-peak"), /^\d[\d.]*( × 10[⁻⁰¹²³⁴⁵⁶⁷⁸⁹]+)? m\/s$/);
    assert.equal(await page.textContent("#energy-flag"), "");
    assert.ok(await page.isHidden("#energy-flag"));
    const label = await page.getAttribute("#energy", "aria-label");
    assert.match(label, /^The largest velocity over the run, on a logarithmic scale: .+ m\/s at [\d.]+ s, .+ m\/s at most\.$/);
    const { inColour, drawn } = await sparkPixels(page, "--warn");
    assert.ok(drawn > 100, `the sparkline drew ${drawn} pixels`);
    assert.equal(inColour, 0, "nothing in the warning's colour");
    // Scrubbed back, the peak is the one of the picture shown, and the line stays.
    const last = await page.textContent("#stat-peak");
    await page.fill("#scrub", "1");
    await page.dispatchEvent("#scrub", "input");
    assert.notEqual(await page.textContent("#stat-peak"), last);
    assert.ok((await sparkPixels(page, "--muted")).drawn > 100);
  }),
);

test("a run that grows once its sources are quiet is flagged before it blows up, and when it does", SLOW, () =>
  withPage("energy-unstable", { expectError: true }, async (page) => {
    const mark = await run(page, fixture("blows-up-2d.toml"));
    // The flag's words and the run's time are kept in the page as the flag first shows (30 to
    // 54 times, at 9.8 to 10.7 s). The run goes on: it grows a thousand times in about 12 s of
    // its time, which the pace makes 0.7 s of a watcher's, so read after the wait they are
    // whatever a busy runner got to: half a second late "4,742 times" at 18.7 s, a second
    // and a half late "10⁷ times" at 32.5 s (in CI once "5,925 times", asked for as digits).
    await lib.waitUntil(
      page,
      "the flag",
      () => {
        const flag = document.querySelector("#energy-flag").textContent;
        if (flag === "") return false;
        window.__flagged ??= { flag, time: document.querySelector("#stat-time").textContent };
        return true;
      },
      undefined,
      { timeout: 120_000 },
    );
    const flagged = await page.evaluate(() => window.__flagged);
    assert.match(flagged.flag, /^The run looks unstable: its largest velocity grew (?:[\d,]+|10[⁰¹²³⁴⁵⁶⁷⁸⁹]+) times from [\d.]+ s, with the sources quiet\./);
    // Flagged as soon as it had grown 30 times from its quietest, at about 10.5 s of 140: long
    // before the solver could tell.
    const [time] = flagged.time.split(" / ").map(Number);
    assert.ok(time < 30, `flagged at ${time} s`);
    assert.equal(await lib.shownErrors(page).then((e) => e.length), 0);
    assert.ok((await sparkPixels(page, "--warn")).inColour > 20, "the growth in the warning's colour");
    assert.match(await page.getAttribute("#energy", "aria-label"), /The run looks unstable/);
    await lib.waitStatus(page, "Stopped", { since: mark, error: true, timeout: 180_000 });
    assert.match(await page.textContent("#error"), /blew up/);
    await lib.waitUntil(page, "the flag to say so", () => document.querySelector("#energy-flag").textContent.startsWith("The wavefield blew up."));
    assert.match(await page.textContent("#energy-flag"), /^The wavefield blew up\. Its largest velocity grew 10[⁰¹²³⁴⁵⁶⁷⁸⁹]+ times from/);
    // The flag is a live region, so a screen reader hears it without looking for it.
    assert.equal(await page.getAttribute("#energy-flag", "role"), "status");
  }),
);
