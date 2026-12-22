// The built page (web/dist) in headless Chromium: it starts on every core when isolated and
// on one otherwise, asks a static host nothing that isn't there, runs, pauses and draws,
// refuses a broken configuration, offers the commands, fits a phone, and sets up every
// example, all without an unexpected error.
// `just web-e2e` runs it; web/e2e/out/ gets a screenshot of each state.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const tiny = await readFile(new URL("fixtures/tiny.toml", import.meta.url), "utf8");
// Whole runs on shared CPUs: room for the slowest machine, though they take seconds here.
const SLOW = { timeout: 240_000 };

let browser, isolated, plain;

// One at a time, so that after() closes whatever started even when the rest failed to: a
// server left listening would keep the run from ever ending.
before(async () => {
  isolated = await lib.servePage();
  plain = await lib.servePage({ plain: true });
  browser = await chromium.launch();
});

after(async () => {
  await browser?.close();
  for (const s of [isolated, plain]) {
    s?.server.closeAllConnections();
    s?.server.close();
  }
});

/// Opens the page (served isolated unless `server` says otherwise) and checks it
/// (lib.withPage).
const withPage = (name, { server = isolated, ...options }, check) => lib.withPage(browser, server.url, name, options, check);

const threadHelpers = (page) => page.workers().filter((w) => /\/pkg-threads\/.*\/workerHelpers\.js$/.test(w.url()));

/// How many cores the browser reports.
const cores = (page) => page.evaluate(() => navigator.hardwareConcurrency);

test("isolated, a small run takes one thread, and a large one a thread per task of its step, up to the cores", SLOW, (t) =>
  withPage("isolated", {}, async (page) => {
    await lib.waitReady(page, { timeout: 10_000 });
    assert.equal(await page.evaluate(() => self.crossOriginIsolated), true);
    const n = await cores(page);
    // The first example, the 2D explosion (6.8 thousand nodes), steps fastest on one thread:
    // the single-threaded build, no helpers.
    assert.equal(await page.textContent("#stat-threads"), n > 1 ? `1 of ${n}` : "1");
    assert.deepEqual(threadHelpers(page), []);
    if (n < 2) return t.skip("one core: the threaded build isn't used");
    // The 3D explosion, 101 × 101 × 67 nodes: 26 bands of rows, so every core up to 26, on a
    // worker started again for it, which sets it up without saying it is ready first.
    let mark = await lib.statusMark(page);
    await page.selectOption("#example", "explosion.toml");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    const want = Math.min(n, 26);
    assert.equal(await page.textContent("#stat-threads"), want < n ? `${want} of ${n}` : `${want}`);
    assert.ok(threadHelpers(page).length > 0, "no worker runs the threaded build's helper");
    assert.deepEqual(await page.evaluate((m) => window.__statuses.slice(m), mark), ["Setting up", "Ready to run"]);
    // Back on one thread for the 2D example, its helpers gone with the worker before.
    mark = await lib.statusMark(page);
    await page.selectOption("#example", "explosion-2d.toml");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.equal(await page.textContent("#stat-threads"), `1 of ${n}`);
    for (let i = 0; i < 50 && threadHelpers(page).length; i++) await lib.sleep(100);
    assert.deepEqual(threadHelpers(page), []);
  }),
);

/// The page as a static host serves it, `mode.json` answered by `answer` (a route's fulfil
/// options; as built when null), the paths it asked for collected in `asked`.
const onStaticHost = (name, answer, asked, options = {}) =>
  withPage(
    name,
    {
      ...options,
      prepare: async (page) => {
        page.on("request", (r) => asked.push(new URL(r.url()).pathname));
        if (answer) await page.route("**/mode.json", (route) => route.fulfill(answer));
      },
    },
    async (page) => {
      await lib.waitReady(page);
      assert.ok(asked.includes("/mode.json"), JSON.stringify(asked));
      // Nothing under /api/: a static host answers it 404, an error in the console.
      assert.deepEqual(asked.filter((p) => p.startsWith("/api/")), []);
      assert.ok(await page.isHidden("#compute"), "the server's solver is offered");
    },
  );

test("asks a static host whether a run server served it, and nothing more of it", SLOW, () => onStaticHost("static-host", null, []));

test("takes any answer but a run server's for a static host, and says nothing of it", SLOW, async () => {
  // Another page's, which the console says nothing of: the page says nothing either.
  await onStaticHost("static-host-html", { status: 200, contentType: "text/html", body: "<!doctype html><title>Not here</title>" }, []);
  await onStaticHost("static-host-null", { status: 200, contentType: "application/json", body: "null" }, []);
  // None at all: the browser's own console line for the 404 is all.
  await onStaticHost("static-host-404", { status: 404, contentType: "text/plain", body: "404" }, [], { allow: /\/mode\.json\b/ });
});

test("runs on one thread when the page isn't isolated", SLOW, () =>
  withPage("plain", { server: plain }, async (page) => {
    await lib.waitReady(page);
    assert.equal(await page.evaluate(() => self.crossOriginIsolated), false);
    assert.equal(await page.textContent("#stat-threads"), "1 (page not isolated)");
    assert.deepEqual(threadHelpers(page), []);
  }),
);

test("runs on one thread when asked to", SLOW, (t) =>
  withPage("threads-1", { query: "?threads=1" }, async (page) => {
    await lib.waitReady(page);
    assert.equal(await page.textContent("#stat-threads"), "1");
    assert.deepEqual(threadHelpers(page), []);
    // Without ?threads=1 the page would run one thread on one core anyway.
    if ((await cores(page)) < 2) t.skip("one core: one thread is the default");
  }),
);

test("runs, pauses and draws the wavefield", SLOW, () =>
  withPage("paused", {}, async (page) => {
    await lib.waitReady(page);
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 60);
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    const [step, total] = await lib.steps(page);
    assert.ok(step >= 60 && step < total, `paused at ${step} of ${total}`);
    const colours = await lib.canvasColours(page, "#section");
    assert.ok(colours > 100, `the section shows ${colours} colours: no wavefield`);
    // The colour scale: ±clip, ±clip/4 and 0 (image::ticks), what the colours mean, and a key.
    const labels = await page.$$eval("#legend-ticks span", (spans) => spans.map((s) => s.textContent));
    assert.ok(labels.length >= 5, `ticks ${JSON.stringify(labels)}`);
    assert.equal(labels[2], "0 m/s");
    assert.match(labels[4], /^\d[\d.]* [nµm]?m\/s$/);
    assert.equal(labels[0], `−${labels[4]}`);
    assert.match(await page.textContent("#legend-caption"), /^vz: red moves down \(\+z\), blue up · colour ∝ √\|vz\|$/);
    const key = await page.$$eval("#key li", (items) => items.map((i) => i.textContent));
    assert.deepEqual(key, ["source", "receivers", "darker band: absorbing layers"]);
    // A light page's map: blue, white and red. White where the wave crosses zero, whichever
    // step the pause fell on.
    const lightest = await lib.lightestLuminance(page, "#section");
    assert.ok(lightest > 0.65, `the luminance of the section's lightest hundredth is ${lightest.toFixed(2)}`);
  }),
);

test("a dark page draws in the dark map, and follows the scheme as it changes", SLOW, () =>
  withPage("dark", { context: { colorScheme: "dark" } }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 100);
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    const luminance = await lib.meanLuminance(page, "#section");
    assert.ok(luminance < 0.35, `the section's mean luminance is ${luminance.toFixed(2)}`);
    assert.ok((await lib.canvasColours(page, "#section")) > 100, "no wavefield");
    // Faster rock, and the absorbing layers, show lighter on it.
    assert.deepEqual(await page.$$eval("#key li", (items) => items.map((i) => i.textContent)), [
      "source",
      "receivers",
      "lighter band: absorbing layers",
    ]);
    // Its text colours keep WCAG AA's 4.5:1 on the panel and the page.
    const ratios = await page.evaluate(() => {
      const style = getComputedStyle(document.documentElement);
      const rgb = (name) => {
        const probe = document.createElement("i");
        probe.style.color = style.getPropertyValue(name);
        document.body.append(probe);
        const value = getComputedStyle(probe).color.match(/\d+/g).map(Number);
        probe.remove();
        return value;
      };
      const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
      const lum = ([r, g, b]) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
      const ratio = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
      const out = {};
      for (const ink of ["--blue", "--ok", "--warn", "--accent", "--muted"]) {
        out[ink] = Math.min(ratio(rgb(ink), rgb("--panel")), ratio(rgb(ink), rgb("--bg")));
      }
      out["white on --accent-fill"] = ratio([255, 255, 255], rgb("--accent-fill"));
      return out;
    });
    for (const [name, ratio] of Object.entries(ratios)) assert.ok(ratio >= 4.5, `${name}: ${ratio.toFixed(2)}`);
    // The system goes light: the paused picture is drawn again in the light map.
    await page.emulateMedia({ colorScheme: "light" });
    await waitLight(page);
    assert.equal(await page.textContent("#status"), "Paused");
  }),
);

/// Waits for the section to be drawn in the light map, its lightest hundredth near white: a
/// theme's change redraws it at the next picture. Not its mean luminance, which is above 0.65
/// only for a run paused in its first fifth (lib.lightestLuminance).
async function waitLight(page) {
  let lightest;
  for (const end = Date.now() + 10_000; Date.now() < end; await lib.sleep(100)) {
    lightest = await lib.lightestLuminance(page, "#section");
    if (lightest > 0.65) return;
  }
  assert.fail(`the luminance of the section's lightest hundredth stayed at ${lightest.toFixed(2)}`);
}

/// Waits for the section to be drawn in the dark map, its mean luminance under 0.35, which a
/// dark picture's is at every step of a run (0.13 at most over the first example's).
async function waitDark(page) {
  let luminance;
  for (const end = Date.now() + 10_000; Date.now() < end; await lib.sleep(100)) {
    luminance = await lib.meanLuminance(page, "#section");
    if (luminance < 0.35) return;
  }
  assert.fail(`the section's mean luminance stayed at ${luminance.toFixed(2)}`);
}

test("the theme switch puts the page in light or dark whatever the system says, and keeps it", SLOW, () =>
  withPage("theme", { context: { colorScheme: "light" } }, async (page) => {
    const theme = () => page.evaluate(() => document.documentElement.dataset.theme);
    const background = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    await lib.waitReady(page);
    assert.equal(await page.inputValue("#theme"), "");
    assert.equal(await theme(), "light");
    const light = await background();
    const mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 100);
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    await waitLight(page);

    // Dark on a light system: the page's colours and the paused picture's map.
    await page.selectOption("#theme", "dark");
    assert.equal(await theme(), "dark");
    assert.notEqual(await background(), light);
    await waitDark(page);
    assert.equal((await page.$$eval("#key li", (items) => items.map((i) => i.textContent)))[2], "lighter band: absorbing layers");
    assert.equal(await page.textContent("#status"), "Paused");
    // The system's change doesn't undo a choice, and the next visit keeps it, dark from the
    // start (theme.js, before the page paints).
    await page.emulateMedia({ colorScheme: "dark" });
    await page.emulateMedia({ colorScheme: "light" });
    await lib.sleep(300);
    assert.equal(await theme(), "dark");
    await page.reload();
    assert.equal(await theme(), "dark");
    await lib.waitReady(page);
    assert.equal(await page.inputValue("#theme"), "dark");

    // Light on a dark system, then back to the system's.
    await page.emulateMedia({ colorScheme: "dark" });
    await page.selectOption("#theme", "light");
    assert.equal(await theme(), "light");
    assert.equal(await background(), light);
    await page.selectOption("#theme", "");
    assert.equal(await theme(), "dark");
    assert.equal(await page.evaluate(() => localStorage.getItem("vibe-rations.theme")), null);
    await page.emulateMedia({ colorScheme: "light" });
    await lib.waitUntil(page, "the system's light theme", () => document.documentElement.dataset.theme === "light");
  }),
);

test("runs a small configuration to the end", SLOW, () =>
  withPage("done", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.match(await page.textContent("#info"), /41 × 41 × 31 nodes/);
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const [step, total] = await lib.steps(page);
    assert.ok(step === total && total > 0, `stopped at ${step} of ${total}`);
    const colours = await lib.canvasColours(page, "#gather");
    assert.ok(colours > 100, `the gather shows ${colours} colours: no traces`);
  }),
);

test("a paused or finished run plays back: a moment of it, round in a loop, live again on Run", SLOW, () =>
  withPage("replay", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-run");
    // Nothing to go back through yet.
    assert.ok(await page.isHidden("#replay"));
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStep(page, 40);
    assert.ok(await page.isHidden("#replay"), "a scrubber while the run goes on");
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    // Paused: back to the start of the run, the stats and the gather's line following.
    assert.ok(await page.isVisible("#replay"), "no scrubber when paused");
    const [paused] = await lib.steps(page);
    await scrub(page, 0);
    assert.equal((await lib.steps(page))[0], 0);
    assert.match(await page.textContent("#stat-time"), /^0\.000 \/ 0\.3\d\d s$/);
    assert.match(await page.textContent("#scrub-time"), /^0\.000 s$/);
    // The progress bars agree with the time beside them.
    const bars = () => page.evaluate(() => ["#progress", "#run-bar-progress"].map((id) => document.querySelector(id).value));
    assert.deepEqual(await bars(), [0, 0]);
    assert.ok(await page.isHidden("#play-overlay"), "the play button covers a picture of the replay");
    // Resume goes on from where the run is, live.
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Running", { since: mark });
    assert.ok(await page.isHidden("#replay"));
    assert.ok((await lib.steps(page))[0] >= paused, "Resume shows the replay's step, not the run's");
    await lib.waitStatus(page, "Done", { since: mark });
    // Done: the middle of the run is another picture, at a time between its start and end.
    assert.ok(await page.isVisible("#replay"), "no scrubber when done");
    const last = await lib.canvasHash(page, "#section");
    const [, total] = await lib.steps(page);
    await scrub(page, 0.5);
    const [step] = await lib.steps(page);
    assert.ok(step > 0 && step < total, `the middle of the replay is step ${step} of ${total}`);
    const [time, duration] = (await page.textContent("#stat-time")).split("/").map(parseFloat);
    assert.ok(time > 0 && time < duration, `the middle of the replay is at ${time} s of ${duration}`);
    for (const value of await bars()) assert.ok(Math.abs(value - step / total) < 1e-9, `a bar at ${value}, the picture at ${step} of ${total}`);
    assert.notEqual(await lib.canvasHash(page, "#section"), last, "the middle of the run looks like its end");
    await lib.screenshot(page, "replay-middle");
    // Loop plays it round.
    await page.click("#loop");
    assert.equal(await page.getAttribute("#loop", "aria-pressed"), "true");
    const seen = new Set();
    for (let i = 0; i < 20 && seen.size < 3; i++) {
      seen.add(await page.inputValue("#scrub"));
      await lib.sleep(100);
    }
    assert.ok(seen.size >= 3, `the loop showed ${seen.size} pictures`);
    await page.click("#loop");
    assert.equal(await page.getAttribute("#loop", "aria-pressed"), "false");
    // A new set-up has nothing to replay.
    mark = await lib.statusMark(page);
    await page.click("#reset");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.ok(await page.isHidden("#replay"));
    assert.equal((await lib.steps(page))[0], 0);
  }),
);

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

test("a change of view ends the replay, and the play button comes back over the run", SLOW, () =>
  withPage("replay-view", {}, async (page) => {
    await pausedTiny(page);
    await scrub(page, 0);
    assert.ok(await page.isHidden("#play-overlay"));
    // Another field ends the replay: the run as it stands is back, and so is its play button.
    await page.click('label:has(> input[name="field"][value="p"])');
    await lib.waitUntil(page, "the replay to end", () => document.querySelector("#replay").hidden);
    await lib.waitUntil(page, "the play button to come back", () => !document.querySelector("#play-overlay").hidden);
    assert.equal(await page.textContent("#run"), "Resume");
    assert.match(await page.textContent("#section-title"), /^Pressure \(p\) on the xz plane/);
  }),
);

test("a change of gain or colours recolours the replay, which goes on", SLOW, () =>
  withPage("replay-recoloured", {}, async (page) => {
    await pausedTiny(page);
    await scrub(page, 0.5);
    const scrubbed = await page.inputValue("#scrub");
    const before = await lib.canvasHash(page, "#section");
    // The gain: the same moment, brighter, and the scale's ticks a quarter of what they were.
    const tick = () => page.$eval("#legend-ticks span:last-child", (s) => s.textContent);
    const ticked = await tick();
    await page.$eval("#gain", (g) => {
      g.value = "2";
      g.dispatchEvent(new Event("input", { bubbles: true }));
    });
    assert.notEqual(await lib.canvasHash(page, "#section"), before, "the gain changed nothing");
    assert.notEqual(await tick(), ticked);
    assert.equal(await page.inputValue("#scrub"), scrubbed);
    // The colour scheme, while the replay loops: it goes on, in the dark map.
    await page.click("#loop");
    assert.ok(await page.isHidden("#play-overlay"));
    await page.emulateMedia({ colorScheme: "dark" });
    await lib.waitUntil(page, "the dark map", () => document.querySelector("#legend-bar").dataset.map === "dark");
    assert.ok(await page.isVisible("#replay"));
    assert.equal(await page.getAttribute("#loop", "aria-pressed"), "true");
    assert.ok((await lib.meanLuminance(page, "#section")) < 0.35, "the replay isn't dark");
  }),
);

test("with Live pictures off, the replay's pictures keep the view they are of", SLOW, () =>
  withPage("replay-own-view", {}, async (page) => {
    await pausedTiny(page);
    assert.match(await page.textContent("#section-title"), /^Vertical velocity \(vz\) on the xz plane/);
    // A change of view sends nothing new: the pictures there are say what they are, the
    // plane they are of, not the new view's; colours are the page's, so they follow it.
    await page.uncheck("#live");
    await page.click('label:has(> input[name="plane"][value="xy"])');
    await lib.sleep(500);
    await scrub(page, 0);
    assert.match(await page.textContent("#section-title"), /^Vertical velocity \(vz\) on the xz plane/);
    await page.emulateMedia({ colorScheme: "dark" });
    await lib.waitUntil(page, "the dark map's key", () => /lighter band: absorbing layers/.test(document.querySelector("#key").textContent));
    // Live again, the new view is drawn.
    await page.check("#live");
    await lib.waitUntil(page, "the xy plane", () => /^Vertical velocity \(vz\) on the xy plane/.test(document.querySelector("#section-title").textContent));
  }),
);

test("Space goes on after the scrubber was clicked, and opens a summary rather than pausing", SLOW, () =>
  withPage("space-after-scrub", {}, async (page) => {
    await pausedTiny(page);
    // Space on a summary opens its details (the memory's parts), and the run stays paused.
    await page.focus("#memory-total");
    const mark = await lib.statusMark(page);
    await page.keyboard.press(" ");
    await lib.waitUntil(page, "the memory's parts", () => document.querySelector("#memory").open);
    assert.equal(await page.textContent("#status"), "Paused");
    // A click on the scrubber goes back through the run and leaves the focus on it; Space,
    // which does nothing to a slider, goes on with the run.
    await page.click("#scrub", { position: { x: 4, y: 4 } });
    assert.equal(await page.evaluate(() => document.activeElement.id), "scrub");
    assert.notEqual(await page.inputValue("#scrub"), await page.getAttribute("#scrub", "max"));
    await page.keyboard.press(" ");
    await lib.waitStatus(page, "Running", { since: mark });
  }),
);

/// Moves the replay's scrubber to `fraction` of the way through it.
async function scrub(page, fraction) {
  await page.$eval(
    "#scrub",
    (input, fraction) => {
      input.value = String(Math.round(fraction * Number(input.max)));
      input.dispatchEvent(new Event("input", { bubbles: true }));
    },
    fraction,
  );
}

test("the list of examples gives their sizes, and an example says what to look for", SLOW, () =>
  withPage("examples-list", {}, async (page) => {
    await lib.waitReady(page);
    // Sized once the first example is set up, while nothing runs.
    const labels = () => page.$$eval("#example option", (os) => Object.fromEntries(os.map((o) => [o.value, o.textContent])));
    await lib.waitUntil(page, "the examples' sizes", () =>
      [...document.querySelectorAll("#example option")].every((o) => / nodes( · |$)/.test(o.textContent)),
    );
    let list = await labels();
    assert.match(list["explosion-2d.toml"], /^Explosion 2D · 6\.8 k nodes · [\d.]+ (KiB|MiB)$/);
    assert.match(list["explosion.toml"], /^Explosion 3D · 683 k nodes · [\d.]+ MiB$/);
    // The same memory as the memory line, which counts it for the example as it is set up.
    const [, memory] = list["explosion-2d.toml"].match(/ · ([^·]+)$/);
    assert.match(await page.textContent("#memory-total"), new RegExp(`^Memory: ${memory.replace(".", "\\.")} of `));
    // What it is, and what to look for: under the picture on a wide screen, in the sidebar
    // under what it is on a phone.
    assert.match(await page.textContent("#example-description"), /^An explosion 300 m under a free surface in 2D/);
    assert.ok(await page.isVisible("#section-look"));
    assert.match(await page.innerText("#section-look"), /the P wave's circle growing from the source; where it meets/);
    assert.match(await page.textContent("#example-look-text"), /^the P wave's circle growing from the source/);
    // A model in files: its memory once it has been set up (where the build has its files).
    if (list["marmousi2-2d.toml"]) {
      assert.match(list["marmousi2-2d.toml"], /^Marmousi2 2D · 34 k nodes$/);
      const mark = await lib.statusMark(page);
      await page.selectOption("#example", "marmousi2-2d.toml");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await lib.waitUntil(page, "Marmousi2's memory in the list", () =>
        / · [\d.]+ MiB$/.test(document.querySelector("#example").selectedOptions[0].textContent),
      );
      list = await labels();
      const [, memory] = list["marmousi2-2d.toml"].match(/ · ([^·]+)$/);
      assert.match(await page.textContent("#memory-total"), new RegExp(`^Memory: ${memory.replace(".", "\\.")} of `));
    }
  }),
);

test("an example in files opened first gets its memory in the list too", SLOW, () =>
  withPage("examples-list-files-first", { query: "?example=marmousi2-2d" }, async (page) => {
    await lib.waitReady(page);
    const label = (file) => page.$eval(`#example option[value="${file}"]`, (o) => o.textContent).catch(() => null);
    // Where the build has Marmousi2's files.
    if ((await page.inputValue("#example")) !== "marmousi2-2d.toml") return;
    await lib.waitUntil(page, "the memory line", () => /^Memory: /.test(document.querySelector("#memory-total").textContent));
    // Opening the list sizes every example; this one's memory is the memory line's.
    await page.focus("#example");
    await lib.waitUntil(page, "Marmousi2's memory in the list", () =>
      / · [\d.]+ MiB$/.test(document.querySelector("#example").selectedOptions[0].textContent),
    );
    const [, memory] = (await label("marmousi2-2d.toml")).match(/^Marmousi2 2D · 34 k nodes · ([^·]+)$/);
    assert.match(await page.textContent("#memory-total"), new RegExp(`^Memory: ${memory.replace(".", "\\.")} of `));
    // The other examples' texts are fetched one at a time after the set-up, and may still be
    // on their way: each is sized as it comes.
    await lib.waitUntil(page, "Marmousi2 50 m's size in the list", () =>
      /^Marmousi2 50 m 3D · /.test(document.querySelector('#example option[value="marmousi2-50m.toml"]').textContent),
    );
  }),
);

test("an inversion too large for the page offers the sphere-inversion example", SLOW, () =>
  withPage("fwi-instead", { query: "?example=explosion" }, async (page) => {
    await lib.waitReady(page);
    await lib.applyTooLarge(page);
    await page.click("#tab-fwi");
    await lib.waitUntil(page, "the inversion's memory", () => document.querySelector("#fwi-memory").dataset.over === "true");
    assert.ok(await page.isVisible("#fwi-instead"), "no example offered");
    // Said first, with why, on the screen the tab opens to; and nothing starts what can't run.
    assert.match(await page.textContent("#fwi-instead-why"), /^This inversion needs 4\.70 GiB of memory; a browser gives one at most 3\.88 GiB\.$/);
    const offer = await page.$eval("#fwi-instead", (e) => e.getBoundingClientRect().bottom);
    assert.ok(offer <= (await page.evaluate(() => innerHeight)), `the offer ends at ${offer}, below the first screen`);
    assert.ok(await page.isDisabled("#fwi-run"), "Invert can be pressed");
    assert.ok(await page.isDisabled("#fwi-gradient"), "Gradient can be pressed");
    assert.match(await page.getAttribute("#fwi-run", "title"), /^This inversion needs/);
    const mark = await lib.statusMark(page);
    await page.click("#fwi-load-example");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.equal(await page.inputValue("#example"), "sphere-inversion.toml");
    await lib.waitUntil(page, "the sphere inversion's memory", () => document.querySelector("#fwi-memory").dataset.over === "false");
    assert.ok(await page.isHidden("#fwi-instead"));
    assert.ok(await page.isEnabled("#fwi-run"));
    assert.ok(await page.isEnabled("#fwi-gradient"));
    assert.equal(await page.getAttribute("#fwi-gradient", "title"), "The observed traces, then the misfit and its gradient at the start");
  }),
);

test("shows a configuration error and won't run it", SLOW, () =>
  withPage("error", { expectError: true }, async (page) => {
    await lib.waitReady(page);
    const toml = await page.inputValue("#editor");
    const misspelt = toml.replace(/^duration =/m, "durration =");
    assert.notEqual(misspelt, toml, "the example has no `duration =` to misspell");
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, misspelt);
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    assert.ok(await page.isVisible("#error"));
    assert.match(await page.textContent("#error"), /durration/);
    await page.click("#tab-run");
    assert.ok(await page.isDisabled("#run"));
  }),
);

test("the memory line follows the configuration as it is typed, and says why one can't be planned", SLOW, () =>
  withPage("memory-error", {}, async (page) => {
    await lib.waitReady(page);
    await lib.waitUntil(page, "the memory line", () => /^Memory: [\d.]+ \S+ of the browser's /.test(document.querySelector("#memory-total").textContent));
    const toml = await page.inputValue("#editor");
    const typed = async (text) => {
      await page.click("#tab-settings");
      await page.fill("#editor", text);
    };
    // Typed, not applied: the line says why there is no plan, in a line, the box the whole of it.
    await typed(toml.replace(/^duration =/m, "durration ="));
    await lib.waitUntil(page, "the memory line's error", () => document.querySelector("#memory").dataset.error === "true");
    assert.ok(await page.isVisible("#memory"), "the memory line is hidden");
    const summary = await page.textContent("#memory-total");
    assert.match(summary, /^Memory: not known, .*durration/);
    assert.doesNotMatch(summary, /\n|\|/, "the summary quotes the configuration");
    await page.click("#memory-total");
    assert.match(await page.textContent("#memory-why"), /durration = 0\.6/);
    assert.ok(await page.isHidden("#memory-parts"));
    // One the solver would refuse to set up: in set-up's words.
    await typed(toml.replace("position = [600.0, 0.0, 300.0]", "position = [6000.0, 0.0, 300.0]"));
    await lib.waitUntil(page, "set-up's refusal", () => /off the grid|outside/.test(document.querySelector("#memory-total").textContent));
    // Planned again once it reads: the parts, no error.
    await typed(toml);
    await lib.waitUntil(page, "the memory line back", () => document.querySelector("#memory").dataset.error === "false");
    assert.match(await page.textContent("#memory-total"), /^Memory: [\d.]+ \S+ of the browser's /);
    assert.ok(await page.isVisible("#memory-parts"));
    assert.ok(await page.isHidden("#memory-why"));
  }),
);

test("the time step switched to dt starts from the step the edited configuration takes", SLOW, () =>
  withPage("dt-switch", {}, async (page) => {
    await lib.waitReady(page);
    const toml = await page.inputValue("#editor");
    const coarser = toml.replace(/^spacing = 12\.0\b/m, "spacing = 24.0");
    assert.notEqual(coarser, toml, "the 2D explosion's spacing isn't 12 m");
    await page.click("#tab-settings");
    await page.fill("#editor", coarser);
    await page.dispatchEvent("#editor", "input");
    // Planned on the page's thread, as the configuration stands (not applied).
    const [planned, applied] = await page.evaluate(async (texts) => {
      const config = await import(new URL("config.js", location).href);
      return texts.map((text) => config.plan(text).dt);
    }, [coarser, toml]);
    assert.ok(planned > 1.5 * applied, `planned ${planned}, applied ${applied}`);
    await lib.waitUntil(page, "the form to follow", () => document.querySelector('[data-path="grid.spacing"][data-index="0"]').value === "24");
    await page.click('label:has(input[name="dt-mode"][value="dt"])');
    await lib.waitUntil(page, "dt in the configuration", () => /^dt = /m.test(document.querySelector("#editor").value));
    const dt = Number(await page.inputValue("#dt"));
    // The edited configuration's step, not the applied run's (about half of it).
    assert.equal(dt, +planned.toPrecision(4), `dt ${dt}, planned ${planned}, applied ${applied}`);
    assert.match(await page.inputValue("#editor"), new RegExp(`^dt = ${String(dt).replace(".", "\\.")}`, "m"));
  }),
);

test("lists the commands and downloads the configuration", SLOW, () =>
  withPage("command", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.waitForSelector("#commands li code");
    let commands = await page.$$eval("#commands li code", (codes) => codes.map((c) => c.textContent));
    const file = await page.inputValue("#command-file");
    // Here, by default: planned without allocating it (`check` would set the run up), then run.
    assert.equal(await page.inputValue("#plan-target"), "here");
    assert.ok(commands.includes(`vibe-rations run ${file}`), `no \`vibe-rations run ${file}\` in ${JSON.stringify(commands)}`);
    assert.ok(commands.includes(`vibe-rations plan ${file}`), `no \`vibe-rations plan ${file}\` in ${JSON.stringify(commands)}`);
    // On a run server: started there, its id kept for the commands that follow it.
    await page.selectOption("#plan-target", "server");
    commands = await page.$$eval("#commands li code", (codes) => codes.map((c) => c.textContent));
    assert.ok(
      commands.some((c) => c.startsWith("id=$(vibe-rations run --remote ") && c.endsWith(` --detach ${file})`)),
      `no \`id=$(vibe-rations run --remote … --detach ${file})\` in ${JSON.stringify(commands)}`,
    );
    assert.ok(commands.some((c) => /^vibe-rations remote \S+ attach "\$\{id:\?[^"]+\}" --out out\/\S+$/.test(c)), JSON.stringify(commands));
    const [download] = await Promise.all([page.waitForEvent("download"), page.click("#download-toml")]);
    assert.equal(download.suggestedFilename(), file);
    assert.equal(await readFile(await download.path(), "utf8"), await page.inputValue("#editor"));
  }),
);

test("fits a phone's width", SLOW, () =>
  withPage("phone", { viewport: { width: 412, height: 839 } }, async (page) => {
    await lib.waitReady(page);
    for (const tab of ["run", "settings", "fwi", "plan"]) {
      await page.click(`#tab-${tab}`);
      const [scroll, client] = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
      assert.ok(scroll <= client, `the ${tab} tab is ${scroll} px wide in a ${client} px window`);
    }
    await page.click("#tab-run");
  }),
);

test("a fresh load plays the 2D explosion to the end by itself, within 30 s", SLOW, () =>
  withPage("autoplay", { autoplay: true }, async (page) => {
    await lib.waitReady(page);
    assert.equal(await page.inputValue("#example"), "explosion-2d.toml");
    // No click: it runs, paced to be seen (and says so), and ends. (30 s is room, not a speed.)
    await lib.waitStep(page, 30);
    await lib.waitUntil(page, "the speed paced", () => document.querySelector("#stat-speed").textContent === "paced to watch");
    await lib.waitStatus(page, "Done", { timeout: 30_000 });
    const [step, total] = await lib.steps(page);
    assert.ok(step === total && total > 0, `stopped at ${step} of ${total}`);
    // Done, nothing is paced: the speed line doesn't say it still is.
    assert.equal(await page.textContent("#stat-speed"), "–");
    assert.ok(await page.isHidden("#play-overlay"));
    assert.ok((await lib.canvasColours(page, "#gather")) > 100, "no traces");
  }),
);

test("with reduced motion nothing plays by itself; the play button over the section starts it", SLOW, () =>
  withPage("autoplay-reduced", { autoplay: true, context: { reducedMotion: "reduce" } }, async (page) => {
    await lib.waitReady(page);
    await lib.sleep(1500);
    assert.equal((await lib.steps(page))[0], 0, "the run started by itself");
    assert.ok(await page.isVisible("#play-overlay"), "no play button over the section");
    assert.equal(await page.getAttribute("#play-overlay", "aria-label"), "Run");
    // No scale for a wavefield there isn't yet.
    assert.ok(await page.isHidden("#section-legend"));
    const mark = await lib.statusMark(page);
    await page.click("#play-overlay");
    await lib.waitStatus(page, "Running", { since: mark });
    await lib.waitStep(page, 10);
    assert.ok(await page.isHidden("#play-overlay"));
    assert.ok(await page.isVisible("#section-legend"));
    await page.click("#run");
    await lib.waitStatus(page, "Paused", { since: mark });
    // Paused, it offers to resume.
    assert.ok(await page.isVisible("#play-overlay"));
    assert.equal(await page.getAttribute("#play-overlay", "aria-label"), "Resume");
  }),
);

/// Fakes the page's visibility, as a tab opened behind another has it: in an init script,
/// before the page loads, or evaluated in it.
const hide = (hidden) => {
  Object.defineProperty(document, "hidden", { value: hidden, configurable: true });
  Object.defineProperty(document, "visibilityState", { value: hidden ? "hidden" : "visible", configurable: true });
};

test("opened in a tab behind another, the first run waits to be seen before it plays", SLOW, () =>
  withPage("autoplay-hidden", { autoplay: true, prepare: (page) => page.addInitScript(hide, true) }, async (page) => {
    await lib.waitReady(page);
    await lib.sleep(1500);
    assert.equal((await lib.steps(page))[0], 0, "the run started while no one could see it");
    assert.equal(await page.textContent("#status"), "Ready to run");
    const mark = await lib.statusMark(page);
    await page.evaluate(hide, false);
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    await lib.waitStatus(page, "Running", { since: mark });
    await lib.waitStep(page, 10);
    // Shown, it plays with its pictures.
    assert.ok(await page.isVisible("#section-legend"));
  }),
);

test("on a phone the run bar keeps play and pause at hand", SLOW, () =>
  withPage("phone-run-bar", { context: { ...lib.playwright().devices["Pixel 7"], deviceScaleFactor: 1 } }, async (page) => {
    await lib.waitReady(page);
    const inView = async () => {
      const box = await page.$eval("#run-bar-play", (b) => {
        const r = b.getBoundingClientRect();
        return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: innerWidth, height: innerHeight };
      });
      return box.top >= 0 && box.bottom <= box.height && box.left >= 0 && box.right <= box.width;
    };
    assert.ok(await page.isVisible("#run-bar-play"));
    assert.ok(await inView(), "the run bar's play button is out of view");
    // The picture takes most of the width, the axes' labels the rest.
    const [picture, width] = await page.$eval("#section", (canvas) => {
      const { data } = canvas.getContext("2d").getImageData(0, Math.round(canvas.height / 2), canvas.width, 1);
      let opaque = 0;
      for (let i = 3; i < data.length; i += 4) opaque += data[i] === 255;
      return [opaque, innerWidth];
    });
    assert.ok(picture > 0.65 * width, `the section is ${picture} px wide in a ${width} px window`);
    // Down the page, it stays.
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    assert.ok(await inView(), "the run bar's play button is out of view at the bottom of the page");
    let mark = await lib.statusMark(page);
    await page.click("#run-bar-play");
    await lib.waitStatus(page, "Running", { since: mark });
    await lib.waitStep(page, 10);
    assert.equal(await page.getAttribute("#run-bar-play", "aria-label"), "Pause");
    assert.match(await page.textContent("#run-bar-time"), /^\d+\.\d\d \/ 0\.60 s$/);
    mark = await lib.statusMark(page);
    await page.click("#run-bar-play");
    await lib.waitStatus(page, "Paused", { since: mark });
    // Space is a keyboard's: not offered on a touch screen.
    assert.ok(await page.isHidden(".key-hint"));
  }),
);

test("sets up every example", SLOW, () =>
  withPage("examples", {}, async (page) => {
    const examples = await fetch(new URL("examples/index.json", isolated.url)).then((r) => r.json());
    assert.ok(examples.length > 0, "no examples");
    await lib.waitReady(page);
    for (const file of examples) {
      if ((await page.inputValue("#example")) !== file) {
        const mark = await lib.statusMark(page);
        await page.selectOption("#example", file);
        await lib.waitStatus(page, "Ready to run", { since: mark });
      }
      // The example's own grid, not the one before it.
      const toml = await fetch(new URL(`examples/${file}`, isolated.url)).then((r) => r.text());
      const points = toml.match(/^points\s*=\s*\[([^\]]*)\]/m)[1].split(",").map((n) => n.trim());
      assert.match(await page.textContent("#info"), new RegExp(`${points.join(" × ")} nodes`), file);
      await lib.screenshot(page, `example-${file.replace(/\.toml$/, "")}`);
    }
  }),
);
