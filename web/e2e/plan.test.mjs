// The Plan tab on the built page (web/dist): a run far too large for the browser still
// planned, the steps for each place (a GPU over SSH, never --gpu through a run server), times
// in s, min or h, the steps as a script, this browser's own speed measured, the choices kept,
// and the tab readable on a phone and in the dark. `just web-e2e` runs it with the others.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const SLOW = { timeout: 240_000 };
const tiny = await readFile(new URL("fixtures/tiny.toml", import.meta.url), "utf8");

let browser, served;

before(async () => {
  served = await lib.servePage();
  browser = await chromium.launch();
});

after(async () => {
  await browser?.close();
  served?.server.closeAllConnections();
  served?.server.close();
});

const withPage = (name, options, check) => lib.withPage(browser, served.url, name, options, check);

/// The steps' commands, in order.
const commandLines = (page) => page.$$eval("#commands li code", (codes) => codes.map((c) => c.textContent));

/// Types `text` into the editor (Settings), not applied, and opens the Plan tab once the plan of
/// it is shown there: its grid, `points`.
async function typeAndPlan(page, text, points) {
  await page.click("#tab-settings");
  await page.fill("#editor", text);
  await page.click("#tab-plan");
  await lib.waitUntil(
    page,
    `the plan of a ${points.join(" × ")} grid`,
    (grid) => !document.querySelector("#plan-facts").hidden && document.querySelector("#plan-accuracy-rows").textContent.includes(grid),
    `${points.join(" × ")}:`,
  );
}

/// Marmousi2's central part with its section repeated across `ny` nodes (the model files are
/// sections, the same at every y), or null where the build hasn't got its files.
async function marmousi(page, ny) {
  const listed = await page.$$eval("#example option", (options) => options.map((o) => o.value));
  if (!listed.includes("marmousi2-central.toml")) return null;
  const mark = await lib.statusMark(page);
  await page.selectOption("#example", "marmousi2-central.toml");
  await lib.waitStatus(page, "Ready to run", { since: mark });
  const toml = await page.inputValue("#editor");
  const wider = toml.replace("points = [241, 41, 141]", `points = [241, ${ny}, 141]`);
  assert.notEqual(wider, toml, "Marmousi2's central grid isn't [241, 41, 141]");
  return wider;
}

test("a run far too large for the browser is still planned: its time step, steps and accuracy, its memory red", SLOW, () =>
  withPage("plan-too-large", {}, async (page) => {
    await lib.waitReady(page);
    const larger = await marmousi(page, 1601);
    if (!larger) return;
    await typeAndPlan(page, larger, [241, 1601, 141]);
    // The memory line under the example: over the browser's limit, red.
    await lib.waitUntil(page, "the memory line over", () => document.querySelector("#memory").dataset.over === "true");
    assert.match(await page.textContent("#memory-total"), /^Memory: [\d.]+ GiB, more than a browser can give \(3\.88 GiB\)$/);
    const red = await page.evaluate(() => {
      const probe = document.createElement("i");
      probe.style.color = "var(--accent)";
      document.body.append(probe);
      const accent = getComputedStyle(probe).color;
      probe.remove();
      return [getComputedStyle(document.querySelector("#memory-total")).color, accent];
    });
    assert.equal(red[0], red[1], "the memory line isn't in the accent's red");
    // The plan says all the same what the run would be.
    assert.ok(await page.isVisible("#plan-facts"));
    assert.equal(await page.textContent("#plan-ppw"), "4.2");
    assert.match(await page.textContent("#plan-dt"), /^1\.980 ms, 85% of the stable step$/);
    assert.match(await page.textContent("#plan-steps"), /^2,020 to 4\.000 s$/);
    assert.equal(await page.textContent("#plan-accuracy-level"), "enough");
    // Its bars: over in this browser, within a workstation's 62 GiB.
    assert.equal(await page.getAttribute('#plan-memory-bars [data-place="browser"]', "data-over"), "true");
    assert.equal(await page.getAttribute('#plan-memory-bars [data-place="machine"]', "data-over"), "false");
    assert.match(await page.textContent("#plan-time-text"), /\d/);
    await lib.screenshot(page, "plan-too-large-tab");
  }),
);

test("over SSH on a GPU the steps run --gpu in tmux; nothing sends --gpu or --shots to a run server", SLOW, () =>
  withPage("plan-ssh-gpu", { query: "?example=layered" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh-gpu");
    await page.fill("#command-target", "gpubox");
    await lib.waitUntil(page, "the GPU's steps", () => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes("--gpu")));
    const lines = await commandLines(page);
    const file = await page.inputValue("#command-file");
    const run = lines.find((c) => c.includes("tmux new -d"));
    assert.ok(run, `no tmux new -d in ${JSON.stringify(lines)}`);
    assert.match(run, new RegExp(`^ssh gpubox 'cd [^']+ && tmux new -d -s \\S+ "vibe-rations run --gpu --out \\S+ ${file.replace(".", "\\.")}"'$`));
    assert.ok(lines.some((c) => c.startsWith("rsync -aR ") && c.includes(file)), "the configuration isn't copied there");
    // Timed on the GPU, its memory measured against the card's.
    assert.match(await page.textContent("#plan-time-on"), /GPU/);
    assert.ok(await page.isVisible('#plan-memory-bars [data-place="gpu"]'));
    // Every place and every way: --remote never with --gpu or --shots (clap refuses them).
    const targets = await page.$$eval("#plan-target option", (options) => options.map((o) => o.value));
    const modes = await page.$$eval("#plan-mode option:not([disabled])", (options) => options.map((o) => o.value));
    for (const target of targets) {
      await page.selectOption("#plan-target", target);
      for (const mode of modes) {
        await page.selectOption("#plan-mode", mode);
        for (const c of await commandLines(page)) {
          assert.ok(!(/--remote\b/.test(c) && /--(gpu|shots)\b/.test(c)), `${target}, ${mode}: ${c}`);
        }
      }
    }
  }),
);

test("the time is said in s, min or h, never as 180 min", SLOW, () =>
  withPage("plan-time", {}, async (page) => {
    await lib.waitReady(page);
    const toml = await page.inputValue("#editor");
    // The 2D explosion run for a hundred times as long, on a grid nine times as wide.
    const longer = toml.replace(/^duration = 0\.6\b/m, "duration = 60.0").replace("points = [101, 1, 67]", "points = [901, 1, 601]");
    assert.notEqual(longer, toml);
    await typeAndPlan(page, longer, [901, 1, 601]);
    const texts = [];
    for (const mode of ["run", "gradient", "gradient-reconstruct"]) {
      for (const profile of ["workstation", "devcontainer", "gpu", "this-browser"]) {
        await page.selectOption("#plan-mode", mode);
        await page.selectOption("#plan-profile", profile);
        texts.push(await page.textContent("#plan-time-text"));
      }
    }
    for (const text of texts) {
      // "45 s", "about 3 min", "12–28 min", "1 h 4 min – 1 h 17 min", "9–11 h".
      assert.match(text, /^(about )?\d+(–\d+)? (s|min|h)( \d+ min)?( – \d+ (min|h)( \d+ min)?)?$/, text);
      assert.doesNotMatch(text, /\b([6-9]\d|\d{3,}) min\b/, text);
      assert.doesNotMatch(text, /\b(9\d|\d{3,}) s\b/, text);
    }
    assert.ok(texts.some((t) => / h\b/.test(t)), `no time in hours: ${JSON.stringify(texts)}`);
  }),
);

test("Copy all as script copies the steps a script holds, the rest as comments", SLOW, () =>
  withPage("plan-script", { context: { permissions: ["clipboard-read", "clipboard-write"] } }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "server");
    await page.fill("#command-target", "me@bigbox");
    await lib.waitUntil(page, "the server's steps", () => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes("--remote me@bigbox")));
    const lines = await commandLines(page);
    // The steps a script leaves to people say so.
    const byHand = await page.$$eval("#commands li.step", (items) =>
      items.filter((i) => i.querySelector(".tag")).map((i) => i.querySelector("code").textContent),
    );
    assert.ok(byHand.some((c) => / list$/.test(c)) && byHand.some((c) => /^just tunnel /.test(c)), JSON.stringify(byHand));
    await page.click("#copy-script");
    const script = await page.evaluate(() => navigator.clipboard.readText());
    assert.match(script, /^#!\/usr\/bin\/env bash\n/);
    assert.match(script, /\nset -euo pipefail\n/);
    const scriptLines = script.split("\n");
    for (const c of lines) assert.equal(scriptLines.includes(c), !byHand.includes(c), c);
    for (const c of byHand) assert.ok(scriptLines.includes(`# By hand, not here: ${c}`), c);
  }),
);

test("a run in this browser measures its speed, which times the browser's plans", SLOW, () =>
  withPage("plan-measured", {}, async (page) => {
    await lib.waitReady(page);
    const threads = await page.textContent("#stat-threads");
    await page.click("#tab-plan");
    await page.selectOption("#plan-profile", "this-browser");
    assert.match(await page.textContent("#plan-profile option[value='this-browser']"), /, not measured yet$/);
    assert.match(await page.textContent("#plan-time-notes"), /not measured here yet/);
    // A small 3D run flat out (live pictures off: not paced to watch).
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    await page.uncheck("#live");
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const kept = await page.evaluate((n) => JSON.parse(localStorage.getItem(`vibe-rations.speed.${n}`)), Number(threads.match(/^\d+/)[0]));
    assert.equal(kept?.length, 1, JSON.stringify(kept));
    assert.ok(kept[0].speed > 0 && kept[0].order === 8, JSON.stringify(kept));
    await page.click("#tab-plan");
    assert.match(await page.textContent("#plan-profile option[value='this-browser']"), /^This browser, \d+ threads?$/);
    assert.match(await page.textContent("#plan-time-notes"), /measured on this page: 1 run\(s\) at order 8/);
  }),
);

test("the choices made are kept for the next visit", SLOW, () =>
  withPage("plan-kept", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh-gpu");
    await page.selectOption("#plan-profile", "devcontainer");
    await page.fill("#command-target", "gpubox");
    await page.reload();
    await lib.waitStatus(page, "Ready to run", { since: 0 });
    assert.equal(await page.inputValue("#plan-target"), "ssh-gpu");
    assert.equal(await page.inputValue("#plan-profile"), "devcontainer");
    assert.equal(await page.inputValue("#command-target"), "gpubox");
    assert.ok(await page.isVisible("#plan-facts"), "the tab chosen isn't the one shown");
  }),
);

/// The WCAG contrast of each element `selector` finds, its text against the colour behind it
/// (the nearest ancestor's that isn't transparent), the least of them.
const contrast = (page, selector) =>
  page.$$eval(selector, (elements) => {
    const rgb = (colour) => {
      const srgb = colour.match(/^color\(srgb ([\d.]+) ([\d.]+) ([\d.]+)(?: \/ ([\d.]+))?\)$/);
      if (srgb) return [...srgb.slice(1, 4).map((c) => 255 * Number(c)), srgb[4] === undefined ? 1 : Number(srgb[4])];
      const [r, g, b, a = 1] = colour.match(/[\d.]+/g).map(Number);
      return [r, g, b, a];
    };
    const behind = (e) => {
      for (let n = e; n; n = n.parentElement) {
        const c = rgb(getComputedStyle(n).backgroundColor);
        if (c[3] > 0.5) return c;
      }
      return [255, 255, 255, 1];
    };
    const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    const lum = ([r, g, b]) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    const ratio = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
    return Math.min(...elements.filter((e) => e.offsetParent).map((e) => ratio(rgb(getComputedStyle(e).color), behind(e))));
  });

for (const scheme of ["light", "dark"]) {
  test(`the Plan tab reads on a phone, ${scheme}: as wide as the screen, its words at AA`, SLOW, () =>
    withPage(`plan-phone-${scheme}`, { viewport: { width: 412, height: 915 }, context: { colorScheme: scheme } }, async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-plan");
      await page.selectOption("#plan-target", "ssh");
      await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
      const [scroll, client] = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
      assert.ok(scroll <= client, `the Plan tab is ${scroll} px wide in a ${client} px window`);
      // A user@host placeholder: its warning shows.
      assert.ok(await page.isVisible(".step-warning"));
      for (const selector of ["#plan-accuracy-level", ".fact h3", ".fact .headline", ".fact .rows dd", ".fact .rows dt", ".bar-amount", ".bar-what", ".step-warning", ".steps .what", ".steps code", ".steps .tag", "#plan-time-work"]) {
        const ratio = await contrast(page, selector);
        assert.ok(ratio >= 4.5, `${selector}: ${ratio.toFixed(2)}`);
      }
      // The facts take the width, not a column of their own.
      const widths = await page.$$eval(".fact", (facts) => facts.map((f) => f.getBoundingClientRect().width));
      assert.ok(widths.every((w) => w > 300), JSON.stringify(widths));
      await lib.screenshot(page, `plan-tab-phone-${scheme}`);
    }),
  );
}
