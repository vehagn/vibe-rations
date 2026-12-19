// The Plan tab on the built page (web/dist): a run far too large for the browser still
// planned, the steps for each place (a GPU over SSH, never --gpu through a run server; a
// gradient and an inversion on a GPU, the CPU beside it where asked, a Mac's GPU), the ways
// that can't run greyed out saying why, times in s, min or h, the steps as a script, a
// gradient's observed traces named, an example named from the checkout, this browser's own
// speed measured, the choices kept, and the tab readable on a phone and in the dark.
// `just web-e2e` runs it with the others.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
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

test("a grid under the minimum never reads as the minimum", SLOW, () =>
  withPage("plan-under-minimum", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    // 1730 m/s at 2.5 × 16.65 Hz on 12 m: 3.46 points per shortest wavelength, under the 3.5
    // that order 8 with optimised coefficients needs, which one decimal would show as 3.5.
    const toml = await page.inputValue("#editor");
    const faster = toml.replace("frequency = 12.0", "frequency = 16.65");
    assert.notEqual(faster, toml, "the 2D explosion's wavelet isn't at 12 Hz");
    await page.click("#tab-settings");
    await page.fill("#editor", faster);
    await page.click("#tab-plan");
    await lib.waitUntil(page, "the plan of 16.65 Hz", () => document.querySelector("#plan-accuracy-level")?.textContent === "too coarse");
    assert.equal(await page.textContent("#plan-ppw"), "3.46");
    assert.match(await page.textContent("#plan-min"), /^3\.5, at order 8 with optimised coefficients$/);
  }),
);

test("over SSH on a GPU the steps run --gpu in tmux; nothing sends --gpu or --shots to a run server", SLOW, () =>
  withPage("plan-ssh-gpu", { query: "?example=layered" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh");
    await page.selectOption("#plan-gpu", "auto");
    await page.fill("#command-target", "gpubox");
    await lib.waitUntil(page, "the GPU's steps", () => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes("--gpu")));
    const lines = await commandLines(page);
    const file = await page.inputValue("#command-file");
    const run = lines.find((c) => c.includes("tmux new -d"));
    assert.ok(run, `no tmux new -d in ${JSON.stringify(lines)}`);
    // In tmux, its output and exit status kept there for the wait that follows.
    assert.match(run, /^ssh gpubox 'cd \S+ && mkdir -p out\/\S+ && if .* tmux new -d -s \S+ '\\''\{ vibe-rations run --gpu --out out\/\S+ /);
    assert.ok(run.includes(` ${file}; echo $? > out/`), run);
    assert.ok(lines.some((c) => c.startsWith("ssh gpubox ") && c.includes("cat out/") && c.includes("exit-status")), "no wait on the run's exit status");
    assert.ok(lines.some((c) => c.startsWith("rsync -aR ") && c.includes(file)), "the configuration isn't copied there");
    // Timed on the GPU, its memory measured against the card's.
    assert.match(await page.textContent("#plan-time-on"), /GPU/);
    assert.ok(await page.isVisible('#plan-memory-bars [data-place="gpu"]'));
    // Every place and every way: --remote never with --gpu or --shots (clap refuses them);
    // nothing says that --gpu takes forward runs only.
    const targets = await page.$$eval("#plan-target option", (options) => options.map((o) => o.value));
    const modes = await page.$$eval("#plan-mode option:not([disabled])", (options) => options.map((o) => o.value));
    for (const target of targets) {
      await page.selectOption("#plan-target", target);
      for (const mode of modes) {
        await page.selectOption("#plan-mode", mode);
        for (const c of await commandLines(page)) {
          assert.ok(!(/--remote\b/.test(c) && /--(gpu|shots)\b/.test(c)), `${target}, ${mode}: ${c}`);
        }
        const words = await page.textContent('[data-panel="plan"]');
        assert.doesNotMatch(words, /takes forward runs only: gradients|step on the CPU: --gpu/, `${target}, ${mode}`);
      }
    }
  }),
);

test("on a GPU a gradient and an inversion step there too, the CPU beside it where asked, each timed and measured on the card", SLOW, () =>
  withPage("plan-gpu-invert", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh");
    await page.fill("#command-target", "gpubox");
    await page.selectOption("#plan-mode", "invert");
    // Chosen, a GPU times the run on one, and the CPU may take shots beside it.
    assert.equal(await page.inputValue("#plan-profile"), "workstation");
    assert.ok(!(await page.isVisible("#plan-cpu-field")));
    await page.selectOption("#plan-gpu", "cuda");
    assert.equal(await page.inputValue("#plan-profile"), "gpu");
    assert.ok(await page.isVisible("#plan-cpu-field"));
    const run = async () => (await commandLines(page)).find((c) => c.includes("tmux new -d")) ?? "";
    const has = (words) => lib.waitUntil(page, words, (w) => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes(w)), words);
    await has("vibe-rations invert --gpu=cuda --out ");
    const notes = () => page.textContent("#plan-time-notes");
    assert.match(await notes(), /a gradient on the GPU takes 5\.0–6\.1 of its forward runs' time/);
    /// The GPU's bar: its need and what it measures, or null.
    const gpuBar = () =>
      page.$$eval('#plan-memory-bars [data-place="gpu"]', (bars) =>
        bars.length ? { amount: bars[0].querySelector(".bar-amount").textContent, note: bars[0].querySelector(".bar-what").title } : null,
      );
    const invert = await gpuBar();
    assert.match(invert?.note ?? "", /^invert --gpu: a shot's gradient at a time/);
    await page.check("#plan-cpu");
    await has("vibe-rations invert --gpu=cuda --cpu --out ");
    assert.match(await notes(), /--cpu: the GPU takes all 2 shots/);
    // A gradient replaying checkpoints there, measured as it holds two solvers; one that
    // rebuilds stays on the CPU, says so, and has no bar on the card.
    await page.selectOption("#plan-mode", "gradient");
    await has("--gpu=cuda");
    assert.match(await run(), /vibe-rations gradient --observed \S+ (--balance )?--gpu=cuda --out /);
    const gradient = await gpuBar();
    assert.match(gradient?.note ?? "", /^gradient --gpu: /);
    await page.selectOption("#plan-mode", "run");
    const forward = await gpuBar();
    assert.match(forward?.note ?? "", /^--gpu: the wavefield/);
    // Two solvers and the strains: more than a forward run (a shot's gradient, the inversion's, as
    // much or less: on this small grid the receivers' 64 MiB buffer is most of either).
    assert.notEqual(gradient.amount, forward.amount, JSON.stringify([invert, gradient, forward]));
    await page.selectOption("#plan-mode", "gradient-reconstruct");
    await lib.waitUntil(page, "the CPU's gradient", () => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes("--reconstruct")));
    assert.doesNotMatch(await run(), /--gpu/);
    assert.match(await page.textContent("#commands"), /rebuilds on the CPU/);
    assert.equal(await gpuBar(), null);
    assert.match(await notes(), /on the CPU beside the GPU/);
    // A Mac's GPU takes forward runs through OpenCL, and no gradients; not CUDA.
    await page.selectOption("#plan-target", "mac");
    assert.equal(await page.inputValue("#plan-profile"), "apple-laptop");
    await page.selectOption("#plan-gpu", "opencl");
    assert.equal(await page.inputValue("#plan-profile"), "apple-gpu");
    await page.selectOption("#plan-mode", "run");
    await has("out/mac/vibe-rations run --gpu=opencl ");
    assert.ok(await gpuBar());
    await page.selectOption("#plan-mode", "invert");
    await lib.waitUntil(page, "the Mac's inversion", () => [...document.querySelectorAll("#commands code")].some((c) => / invert /.test(c.textContent)));
    assert.doesNotMatch(await commandLines(page).then((l) => l.join("\n")), /--gpu|--cpu/);
    assert.match(await page.textContent("#commands"), /no double precision/);
    assert.ok(!(await page.isVisible("#plan-cpu-field")));
    assert.equal(await gpuBar(), null);
    // The dev container has none.
    await page.selectOption("#plan-target", "devcontainer");
    assert.ok(!(await page.isVisible("#plan-gpu-field")));
    assert.equal(await page.inputValue("#plan-profile"), "devcontainer");
    assert.doesNotMatch(await commandLines(page).then((l) => l.join("\n")), /--gpu/);
  }),
);

test("a model that attenuates is offered no gradient rebuilt backwards, and is told why", SLOW, () =>
  withPage("plan-attenuates", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-mode", "gradient-reconstruct");
    // The 2D explosion's rock given a qs: its gradients replay checkpoints, as a step that
    // loses can't be taken back, so neither way of rebuilding the forward wavefield is
    // offered, each saying so in the run's words, and the one chosen falls back to a run.
    const toml = await page.inputValue("#editor");
    const lossy = toml.replace(/^rho = 2400\.0$/m, "rho = 2400.0\nqs = 30.0");
    assert.notEqual(lossy, toml);
    await typeAndPlan(page, lossy, [101, 1, 67]);
    await lib.waitUntil(page, "the rebuilt gradient refused", () => document.querySelector('#plan-mode option[value="gradient-reconstruct"]').disabled);
    const why = "Refused: the model attenuates (qp, qs), and a step in such a medium can't be taken back: its gradients replay checkpoints (leave out --reconstruct, --surface and reconstruct = true)";
    const offered = await page.$$eval("#plan-mode option", (os) => os.map((o) => [o.value, o.disabled, o.title]));
    assert.deepEqual(
      offered.filter(([mode]) => mode.startsWith("gradient")),
      [
        ["gradient", false, ""],
        ["gradient-reconstruct", true, why],
        ["gradient-surface", true, why],
      ],
    );
    assert.equal(await page.inputValue("#plan-mode"), "run");
    await page.selectOption("#plan-mode", "gradient");
    assert.match(await page.textContent("#commands"), /vibe-rations gradient --observed /);
    assert.doesNotMatch(await page.textContent("#commands"), /--reconstruct/);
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
    // A 2D grid has no room for a surface inside its layers: that way is not offered, and says why.
    const surface = await page.$eval('#plan-mode option[value="gradient-surface"]', (o) => ({ disabled: o.disabled, title: o.title }));
    assert.ok(surface.disabled, "gradient --surface offered on a 2D grid");
    assert.match(surface.title, /^Refused on this grid: the surface \d+ nodes in from the layers leaves no room/);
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
    assert.ok(byHand.some((c) => / list$/.test(c)) && byHand.some((c) => /^ssh -N .* me@bigbox$/.test(c)), JSON.stringify(byHand));
    await page.click("#copy-script");
    const script = await page.evaluate(() => navigator.clipboard.readText());
    assert.match(script, /^#!\/usr\/bin\/env bash\n/);
    assert.match(script, /\nset -euo pipefail\n/);
    const scriptLines = script.split("\n");
    for (const c of lines) assert.equal(scriptLines.includes(c), !byHand.includes(c), c);
    for (const c of byHand) assert.ok(scriptLines.includes(`# By hand, not here: ${c}`), c);
    // Each Copy button is named for its step, to a screen reader as to the eye.
    const whats = await page.$$eval("#commands li.step .what > span:first-child", (spans) => spans.map((s) => s.textContent));
    assert.equal(new Set(whats).size, whats.length, JSON.stringify(whats));
    for (const what of whats) assert.equal(await page.getByRole("button", { name: `Copy: ${what}`, exact: true }).count(), 1, what);
  }),
);

test("where the page may not write the clipboard, Copy selects its command and Copy all as script shows the script, selected", SLOW, async () => {
  // A host name over plain http is no secure context: no navigator.clipboard.
  const insecure = await chromium.launch({ args: ["--host-resolver-rules=MAP planbox.test 127.0.0.1"] });
  try {
    // Not isolated there either: the browser says it ignores the page's COOP header.
    const allow = /Cross-Origin-Opener-Policy header has been ignored/;
    await lib.withPage(insecure, `http://planbox.test:${new URL(served.url).port}/`, "copy-insecure", { allow }, async (page) => {
      await lib.waitReady(page);
      assert.equal(await page.evaluate(() => window.isSecureContext || "clipboard" in navigator), false);
      await page.click("#tab-plan");
      const said = /^(Copied|Selected: copy it)$/;
      const first = page.locator("#commands li.step").first();
      await first.locator("button.copy").click();
      assert.equal(await page.evaluate(() => String(getSelection())), await first.locator("code").textContent());
      assert.match(await first.locator("button.copy").textContent(), said);
      await page.click("#copy-script");
      const shown = () =>
        page.$eval("#script-text", (t) => ({ hidden: t.hidden, value: t.value, focused: document.activeElement === t, selected: t.value.slice(t.selectionStart, t.selectionEnd) }));
      const script = await shown();
      assert.equal(script.hidden, false);
      assert.match(script.value, /set -euo pipefail/);
      assert.ok(script.focused);
      assert.equal(script.selected, script.value);
      assert.match(await page.textContent("#copy-script"), said);
      // It follows the steps.
      await page.click(".plan-flags summary");
      await page.fill("#command-file", "elsewhere.toml");
      await lib.waitUntil(page, "the script of the new name", () => document.querySelector("#script-text").value.includes("elsewhere.toml"));
    });
  } finally {
    await insecure.close();
  }
});

test("a gradient's run is left to people until its observed traces are named, then takes them", SLOW, () =>
  withPage("plan-observed", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "here");
    await page.click(".plan-flags summary");
    assert.equal(await page.isVisible("#plan-observed-field"), false, "a forward run asks for observed traces");
    await page.selectOption("#plan-mode", "gradient");
    const run = () =>
      page.$$eval('#commands li.step[data-group="run"]', (items) =>
        items.map((i) => ({ command: i.querySelector("code").textContent, byHand: Boolean(i.querySelector(".tag")), warning: i.querySelector(".step-warning")?.textContent ?? "" })),
      );
    await lib.waitUntil(page, "the gradient's steps", () => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes("vibe-rations gradient")));
    let [step] = await run();
    // Nothing named: the directory it would read isn't anywhere, so no script runs it.
    assert.ok(step.byHand, JSON.stringify(step));
    assert.match(step.warning, /^Name the observed traces' directory \(File and flags, Observed traces\)/);
    assert.ok(await page.isVisible("#plan-observed-field"));
    await page.fill("#plan-observed", "shots/obs");
    await lib.waitUntil(page, "the traces named", () => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.includes("--observed shots/obs ")));
    [step] = await run();
    assert.ok(!step.byHand, JSON.stringify(step));
    assert.match(step.warning, /reads the observed traces in shots\/obs/);
    // Kept for the next visit, as the other choices are.
    await page.reload();
    await lib.waitStatus(page, "Ready to run", { since: 0 });
    assert.equal(await page.inputValue("#plan-observed"), "shots/obs");
    assert.match((await run())[0].command, / --observed shots\/obs /);
  }),
);

test("on a Mac or in the dev container an example is the checkout's examples/<file>; edited, it is said where to go", SLOW, () =>
  withPage("plan-checkout", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    const file = await page.inputValue("#command-file");
    const plan = async () =>
      (
        await page.$$eval('#commands li.step[data-group="plan"]', (items) =>
          items.map((i) => ({ command: i.querySelector("code").textContent, what: i.querySelector(".what").textContent })),
        )
      )[0];
    const planned = (program) =>
      lib.waitUntil(page, `${program}'s plan`, (p) => [...document.querySelectorAll("#commands code")].some((c) => c.textContent.startsWith(p)), `${program} plan `);
    for (const [target, program] of [
      ["mac", "out/mac/vibe-rations"],
      ["devcontainer", "just in"],
      ["here", "vibe-rations"],
    ]) {
      await page.selectOption("#plan-target", target);
      await planned(program);
      const step = await plan();
      // From the checkout's root, where the example is; here, as it is named.
      assert.equal(step.command, `${program} plan ${target === "here" ? "" : "examples/"}${file}`);
      assert.doesNotMatch(step.what, /checkout's root/);
    }
    // Edited, it is the visitor's own: as named, and where to put it said.
    await page.selectOption("#plan-target", "mac");
    const toml = await page.inputValue("#editor");
    await typeAndPlan(page, toml.replace("points = [101, 1, 67]", "points = [121, 1, 67]"), [121, 1, 67]);
    await planned("out/mac/vibe-rations");
    const own = await plan();
    assert.equal(own.command, `out/mac/vibe-rations plan ${file}`);
    assert.ok(own.what.includes(`from the checkout's root: put ${file} there`), own.what);
  }),
);

test("a run in this browser measures its speed, which times the browser's plans", SLOW, () =>
  withPage("plan-measured", {}, async (page) => {
    await lib.waitReady(page);
    const threads = await page.textContent("#stat-threads");
    await page.click("#tab-plan");
    await page.selectOption("#plan-profile", "this-browser");
    assert.match(await page.textContent("#plan-profile option[value='this-browser']"), / \(not timed\)$/);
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
    assert.match(await page.textContent("#plan-time-notes"), /measured on this page: 1 run at order 8/);
  }),
);

/// What localStorage may hold under a speed's key that measuredSpeed never wrote (another
/// version of the page's, a hand edit): each as good as nothing measured. The first three once
/// stopped the page from starting, or a run from being measured.
const BAD_SPEEDS = ['"fast"', "[null]", "{}", "5", "[5, 6]", '[{"speed":1e-300,"order":8}]', '[{"speed":"fast","order":8}]', '[{"speed":100}]', '[{"speed":-100,"order":8}]', '[{"speed":100,"order":3}]', "{oops"];

/// Puts `value` under every thread count's speed key.
const storeSpeeds = (page, value) =>
  page.evaluate((v) => {
    for (let t = 1; t <= 64; t++) localStorage.setItem(`vibe-rations.speed.${t}`, v);
  }, value);

/// This browser chosen to time on, in the Plan tab: not measured yet, timed in words, and bundled.
async function timedAsNotMeasured(page, stored) {
  await page.click("#tab-plan");
  await page.selectOption("#plan-profile", "this-browser");
  assert.match(await page.textContent("#plan-profile option[value='this-browser']"), / \(not timed\)$/, stored);
  const time = await page.textContent("#plan-time-text");
  assert.ok(time !== "–" && time.length < 30, `${stored}: ${time}`);
  assert.doesNotMatch(await page.textContent("#plan-time-work"), /profile| 0 Mcell/, stored);
  assert.match(await page.textContent("#plan-time-notes"), /not measured here yet/, stored);
  const download = page.waitForEvent("download");
  await page.click("#download-bundle");
  assert.match((await download).suggestedFilename(), /\.zip$/, stored);
  assert.ok(await page.isHidden("#bundle-error"), `${stored}: ${await page.textContent("#bundle-error")}`);
}

for (const stored of BAD_SPEEDS.slice(0, 3)) {
  test(`a speed stored as ${stored} is as good as none: the page starts, and a run measures its own`, SLOW, () =>
    withPage("plan-stored-speed", {
      prepare: (page) =>
        page.addInitScript((value) => {
          if (sessionStorage.getItem("seeded")) return;
          for (let t = 1; t <= 64; t++) localStorage.setItem(`vibe-rations.speed.${t}`, value);
          sessionStorage.setItem("seeded", "1");
        }, stored),
    }, async (page) => {
      await lib.waitReady(page);
      const threads = Number((await page.textContent("#stat-threads")).match(/^\d+/)[0]);
      await timedAsNotMeasured(page, stored);
      const mark = await lib.statusMark(page);
      await lib.applyConfig(page, tiny);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await page.click("#tab-run");
      await page.uncheck("#live");
      await page.click("#run");
      await lib.waitStatus(page, "Done", { since: mark });
      const kept = await page.evaluate((n) => JSON.parse(localStorage.getItem(`vibe-rations.speed.${n}`)), threads);
      assert.equal(kept?.length, 1, JSON.stringify(kept));
      assert.ok(kept[0].speed > 0 && kept[0].order === 8, JSON.stringify(kept));
      await page.click("#tab-plan");
      assert.match(await page.textContent("#plan-time-notes"), /measured on this page: 1 run at order 8/);
    }),
  );
}

test("speeds stored in any other shape, or out of range, are as good as none: planned and bundled", SLOW, () =>
  withPage("plan-stored-speeds", {}, async (page) => {
    await lib.waitReady(page);
    for (const stored of BAD_SPEEDS.slice(3)) {
      await storeSpeeds(page, stored);
      await page.reload();
      await lib.waitStatus(page, "Ready to run", { since: 0 });
      await timedAsNotMeasured(page, stored);
    }
  }),
);

/// A run's file in fixtures/speeds: as the solver wrote it for tiny.toml (run.json,
/// gradient.json), as versions before speeds were recorded wrote it (old/), or cut short
/// (broken/).
const speedFile = (path) => fileURLToPath(new URL(`fixtures/speeds/${path}`, import.meta.url));

/// The file dialogs `page` opens, in turn (`next()`), caught from before it loads: one listened
/// for just before the key that opens it was missed once (1 of 41 tests run beside
/// look.test.mjs waited a minute for it), most likely as Playwright turns the dialogs'
/// interception on in the browser while the key is on its way.
function fileDialogs(page) {
  const opened = [];
  let waiting = null;
  page.on("filechooser", (chooser) => {
    if (waiting) waiting(chooser);
    else opened.push(chooser);
    waiting = null;
  });
  return { next: () => (opened.length ? Promise.resolve(opened.shift()) : new Promise((resolve) => (waiting = resolve))) };
}

/// Chooses `path` in Import run.json…'s dialog (one of `dialogs`), opened from the keyboard,
/// and waits until the page has read it (it reads a file asynchronously): what it says of an
/// import has changed.
async function importFile(page, dialogs, path) {
  const said = () => {
    const error = document.querySelector("#plan-import-error");
    return JSON.stringify([error.hidden, error.textContent, document.querySelector("#plan-imported-text").textContent]);
  };
  const before = await page.evaluate(said);
  await page.focus("#plan-import-button");
  const [chooser] = await Promise.all([dialogs.next(), page.keyboard.press("Enter")]);
  await chooser.setFiles(speedFile(path));
  await lib.waitUntil(page, `${path} read`, ([said, before]) => new Function(`return (${said})()`)() !== before, [said.toString(), before]);
}

test("Import run.json… takes a run's speed for a machine of its own, refuses an old or broken file in words, and forgets it", SLOW, () => {
  let dialogs;
  return withPage("plan-import", { prepare: (page) => (dialogs = fileDialogs(page)) }, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, tiny);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-plan");
    await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
    // Reached from the machine's choice by Tab, a 44 px target, saying what it takes.
    await page.focus("#plan-profile");
    await page.keyboard.press("Tab");
    assert.equal(await page.evaluate(() => document.activeElement.id), "plan-import-button");
    const box = await page.locator("#plan-import-button").boundingBox();
    assert.ok(box.width >= 44 && box.height >= 44, JSON.stringify(box));
    assert.equal(await page.getAttribute("#plan-import", "accept"), ".json,application/json");
    assert.match(await page.textContent("#plan-import-hint"), /run\.json, gradient\.json or inversion\.json/);
    const options = () => page.$$eval("#plan-profile option", (all) => all.map((o) => o.value));
    // Older and broken files: refused, saying why, nothing kept.
    await importFile(page, dialogs, "old/run.json");
    assert.equal(
      await page.textContent("#plan-import-error"),
      "Not imported: run.json records no speed: a version of vibe-rations from before runs recorded theirs wrote it, or its run stopped before any of it was timed; run it again with this version",
    );
    await importFile(page, dialogs, "broken/run.json");
    assert.match(await page.textContent("#plan-import-error"), /^Not imported: run\.json isn't JSON, as a run's run\.json, gradient\.json or inversion\.json is: EOF while parsing/);
    assert.ok(await page.isVisible("#plan-import-error"));
    assert.ok(!(await options()).includes("measured"));
    assert.ok(await page.isHidden("#plan-imported"));
    assert.equal(await page.evaluate(() => localStorage.getItem("vibe-rations.imported")), null);
    // A run's: its speed times the run, as a machine of its own, chosen.
    await importFile(page, dialogs, "run.json");
    assert.ok(await page.isHidden("#plan-import-error"));
    assert.equal(await page.inputValue("#plan-profile"), "measured");
    assert.equal(await page.textContent("#plan-profile option[value='measured']"), "Measured (run.json, 4 threads)");
    assert.equal(await page.textContent("#plan-imported-text"), "Imported: 35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json");
    assert.equal(await page.textContent("#plan-time-on"), "on Measured (run.json, 4 threads)");
    assert.match(await page.textContent("#plan-time-work"), / at 35 Mcell\/s,/);
    // Said to a screen reader too: a status there before it changed, as the error is an alert.
    // The line is emptied and then filled in the next frame (plan.js's say), so a screen
    // reader takes the same words twice as news: wait for that frame.
    const spoken = (re) => lib.waitUntil(page, "the words said", (re) => new RegExp(re).test(document.querySelector("#plan-import-said").textContent), re);
    await spoken("^Imported: ");
    assert.equal(
      await page.locator("#plan-import-said").ariaSnapshot(),
      "- status: \"Imported: 35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json. The plan is timed on it.\"",
    );
    assert.ok(
      (await page.$$eval("#plan-time-notes li", (all) => all.map((li) => li.textContent))).includes(
        "measured where run.json was written: 35.5 Mcell/s at order 8, 4 threads, AVX2 loops",
      ),
    );
    // Bundled with it.
    const download = page.waitForEvent("download");
    await page.click("#download-bundle");
    assert.match((await download).suggestedFilename(), /\.zip$/);
    assert.ok(await page.isHidden("#bundle-error"), await page.textContent("#bundle-error"));
    // Kept for the next visit, chosen still.
    await page.reload();
    await lib.waitStatus(page, "Ready to run", { since: 0 });
    await page.click("#tab-plan");
    assert.equal(await page.inputValue("#plan-profile"), "measured");
    assert.equal(await page.textContent("#plan-imported-text"), "Imported: 35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json");
    // A gradient's replaces it; its name fits a phone's select.
    await importFile(page, dialogs, "gradient.json");
    assert.equal(await page.textContent("#plan-imported-text"), "Imported: 44.5 Mcell/s at order 8, 4 threads, AVX2 loops; from gradient.json");
    assert.deepEqual((await options()).filter((id) => id === "measured"), ["measured"]);
    await page.setViewportSize({ width: 360, height: 800 });
    await lib.waitUntil(page, "the phone's select", () => document.querySelector("#plan-profile").clientWidth < 320);
    const [text, room] = await page.$eval("#plan-profile", (select) => {
      const ctx = document.createElement("canvas").getContext("2d");
      ctx.font = getComputedStyle(select).font;
      return [ctx.measureText(select.selectedOptions[0].text).width, select.clientWidth - 36];
    });
    assert.ok(text <= room, `${text} px of words in ${room} px`);
    // A run slower than 0.5 Mcell/s (a large grid on a small machine) is timed at its figure,
    // not at 0.
    const imported = JSON.parse(await page.evaluate(() => localStorage.getItem("vibe-rations.imported")));
    await page.evaluate((v) => localStorage.setItem("vibe-rations.imported", JSON.stringify(v)), { ...imported, mcells_per_second: 0.314 });
    await page.reload();
    await lib.waitStatus(page, "Ready to run", { since: 0 });
    await page.click("#tab-plan");
    assert.equal(await page.inputValue("#plan-profile"), "measured");
    assert.match(await page.textContent("#plan-time-work"), / at 0\.31 Mcell\/s,/);
    // Forgotten: the machine goes, and the place's own is chosen.
    await page.click("#plan-forget-import");
    assert.ok(await page.isHidden("#plan-imported"));
    await spoken("^Forgotten: ");
    assert.match(await page.textContent("#plan-import-said"), /^Forgotten: the plan is timed on .+ again\.$/);
    assert.ok(!(await options()).includes("measured"));
    assert.notEqual(await page.inputValue("#plan-profile"), "");
    assert.equal(await page.evaluate(() => localStorage.getItem("vibe-rations.imported")), null);
    assert.equal(await page.evaluate(() => document.activeElement.id), "plan-import-button");
    // What the key holds that is no run's speed is as good as nothing imported.
    const kept = JSON.parse(await readFile(speedFile("run.json"), "utf8"));
    for (const bad of [{ ...kept, mcells_per_second: 0 }, { ...kept, order: 5 }, { from: "run.json" }, "oops"]) {
      await page.evaluate((v) => localStorage.setItem("vibe-rations.imported", typeof v === "string" ? v : JSON.stringify(v)), bad);
      await page.reload();
      await lib.waitStatus(page, "Ready to run", { since: 0 });
      await page.click("#tab-plan");
      assert.ok(!(await options()).includes("measured"), JSON.stringify(bad));
      assert.ok(await page.isHidden("#plan-imported"), JSON.stringify(bad));
    }
  });
});

test("the choices made are kept for the next visit", SLOW, () =>
  withPage("plan-kept", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh");
    await page.selectOption("#plan-gpu", "opencl");
    await page.selectOption("#plan-profile", "devcontainer");
    await page.fill("#command-target", "gpubox");
    await page.reload();
    await lib.waitStatus(page, "Ready to run", { since: 0 });
    assert.equal(await page.inputValue("#plan-target"), "ssh");
    assert.equal(await page.inputValue("#plan-gpu"), "opencl");
    assert.equal(await page.inputValue("#plan-profile"), "devcontainer");
    assert.equal(await page.inputValue("#command-target"), "gpubox");
    // "Over SSH, on a GPU", as an earlier page kept it, is SSH with any GPU.
    await page.evaluate(() => localStorage.setItem("vibe-rations.plan", JSON.stringify({ target: "ssh-gpu", profile: "gpu" })));
    await page.reload();
    await lib.waitStatus(page, "Ready to run", { since: 0 });
    assert.deepEqual(
      [await page.inputValue("#plan-target"), await page.inputValue("#plan-gpu"), await page.inputValue("#plan-profile")],
      ["ssh", "auto", "gpu"],
    );
    assert.ok(await page.isVisible("#plan-facts"), "the tab chosen isn't the one shown");
    // A plan of an edit leaves the machines' list as it is (one open in the visitor's hand
    // would close if its options were made again).
    await page.$eval("#plan-profile", (select) => (select.options[0].kept = true));
    const toml = await page.inputValue("#editor");
    await typeAndPlan(page, toml.replace("points = [101, 1, 67]", "points = [121, 1, 67]"), [121, 1, 67]);
    assert.ok(await page.$eval("#plan-profile", (select) => select.options[0].kept), "the list was made again");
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
  // A large phone in the light, a small one in the dark.
  const width = scheme === "light" ? 412 : 360;
  test(`the Plan tab reads on a phone, ${scheme}: as wide as the screen, its words at AA`, SLOW, () =>
    withPage(`plan-phone-${scheme}`, { viewport: { width, height: 915 }, context: { colorScheme: scheme } }, async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-plan");
      await page.selectOption("#plan-target", "ssh");
      await lib.waitUntil(page, "the plan", () => !document.querySelector("#plan-facts").hidden);
      const [scroll, client] = await page.evaluate(() => [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
      assert.ok(scroll <= client, `the Plan tab is ${scroll} px wide in a ${client} px window`);
      // A user@host placeholder: its warning shows.
      assert.ok(await page.isVisible(".step-warning"));
      // Each choice's words fit its select, whichever is chosen.
      for (const id of await page.$$eval(".plan-choices select", (selects) => selects.filter((s) => s.offsetParent).map((s) => s.id))) {
        const clipped = await page.$eval(`#${id}`, (select) => {
          const ctx = document.createElement("canvas").getContext("2d");
          ctx.font = getComputedStyle(select).font;
          const room = select.clientWidth - 36;
          return [...select.options].map((o) => [o.text, ctx.measureText(o.text).width]).filter(([, w]) => w > room).map(([t, w]) => `${t}: ${w.toFixed(0)} px in ${room}`);
        });
        assert.deepEqual(clipped, [], `#${id}`);
      }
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

/// The entries of a zip, {name: bytes}, read by its central directory (stored entries: the
/// page's bundles aren't compressed).
function unzip(zip) {
  const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
  let end = zip.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054b50) end -= 1;
  assert.ok(end >= 0, "no end of central directory");
  const count = view.getUint16(end + 10, true);
  let at = view.getUint32(end + 16, true);
  const entries = {};
  for (let i = 0; i < count; i++) {
    assert.equal(view.getUint32(at, true), 0x02014b50, "a central directory entry");
    assert.equal(view.getUint16(at + 10, true), 0, "stored, not compressed");
    const size = view.getUint32(at + 20, true);
    const [nameLength, extra, comment] = [28, 30, 32].map((o) => view.getUint16(at + o, true));
    const name = new TextDecoder().decode(zip.subarray(at + 46, at + 46 + nameLength));
    const local = view.getUint32(at + 42, true);
    const start = local + 30 + view.getUint16(local + 26, true) + view.getUint16(local + 28, true);
    entries[name] = zip.subarray(start, start + size);
    at += 46 + nameLength + extra + comment;
  }
  return entries;
}

/// Clicks "Download bundle (.zip)" and reads the zip it gives.
async function downloadBundle(page) {
  await page.click("#tab-plan");
  const [download] = await Promise.all([page.waitForEvent("download"), page.click("#download-bundle")]);
  return { name: download.suggestedFilename(), entries: unzip(new Uint8Array(await readFile(await download.path()))) };
}

const served25m = (name) => readFile(new URL(`../dist/examples/marmousi2/25m-central/${name}`, import.meta.url)).catch(() => null);

test("while a new configuration's model files arrive, the plan of the one before is said to be on its way", SLOW, () =>
  withPage("plan-pending", {
    // A slow line: each model file 3 s late.
    prepare: (page) => page.route(/\.npy$/, async (route) => {
      await lib.sleep(3000);
      await route.continue();
    }),
  }, async (page) => {
    await lib.waitReady(page);
    const listed = await page.$$eval("#example option", (options) => options.map((o) => o.value));
    if (!listed.includes("marmousi2-2d.toml")) return; // a build without the Marmousi2 files
    await page.click("#tab-plan");
    const marmousi = await page.evaluate(() => fetch("examples/marmousi2-2d.toml").then((r) => r.text()));
    await page.click("#tab-settings");
    await page.fill("#editor", marmousi);
    await page.click("#tab-plan");
    const state = () =>
      page.evaluate(() => ({
        pending: !document.querySelector("#plan-pending").hidden,
        facts: document.querySelector("#plan-facts").dataset.pending,
        memory: document.querySelector("#memory-total").textContent,
        warnings: [...document.querySelectorAll("#commands .step-warning")].map((w) => w.textContent),
      }));
    // Once the edit is planned (after a pause in typing), until its files come.
    await lib.waitUntil(page, "the memory line waiting", () => /^Memory: planning/.test(document.querySelector("#memory-total").textContent));
    const waiting = await state();
    assert.ok(waiting.pending, JSON.stringify(waiting));
    assert.equal(waiting.facts, "true");
    await lib.waitUntil(page, "the new plan", () => document.querySelector("#plan-pending").hidden, undefined, { timeout: 30_000 });
    const planned = await state();
    assert.equal(planned.facts, "false");
    assert.match(await page.textContent("#plan-accuracy-rows"), /241 × 1 × 141:/);
    assert.match(planned.memory, /^Memory: [\d.]+ MiB of the browser's/);
  }),
);

test("the Disk card and what comes back follow the way chosen; the memory bars say what they measure", SLOW, () =>
  withPage("plan-disk", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh");
    /// The Disk card for the way `mode`: its aside, total, rows' names and the fetch line.
    const disk = async (mode) => {
      await page.selectOption("#plan-mode", mode);
      return page.evaluate(() => ({
        aside: document.querySelector("#plan-disk-mode").textContent,
        total: document.querySelector("#plan-disk-total").textContent,
        rows: [...document.querySelectorAll("#plan-disk-rows dt")].map((dt) => dt.textContent),
        fetch: document.querySelector("#plan-fetch").textContent,
        browser: document.querySelector('#plan-memory-bars [data-place="browser"] .bar-what').textContent,
      }));
    };
    const run = await disk("run");
    const shots = await disk("shots");
    const gradient = await disk("gradient");
    const invert = await disk("invert");
    for (const d of [run, shots, gradient, invert]) assert.equal(d.fetch, `Copied back over the network: ${d.total}`, JSON.stringify(d));
    assert.equal(run.aside, "a forward run");
    assert.ok(run.rows.includes("Traces") && !run.rows.includes("Model"), JSON.stringify(run));
    assert.match(shots.aside, /^2 shots/);
    assert.ok(shots.rows.includes("Each shot") && !shots.rows.includes("Model"), JSON.stringify(shots));
    assert.ok(gradient.rows.includes("Traces") && gradient.rows.includes("Model"), JSON.stringify(gradient));
    assert.deepEqual(invert.rows, ["Model"]);
    // A forward run's files, twice them, with the gradient's arrays, the model alone.
    assert.equal(new Set([run.total, shots.total, gradient.total, invert.total]).size, 4, JSON.stringify([run, shots, gradient, invert]));
    // The browser's bar is a forward run's, said so under another way.
    assert.equal(run.browser, "This browser");
    assert.equal(invert.browser, "This browser (a forward run)");
    // A GPU's bar where the place may have one that takes the way chosen: a Mac's forward
    // runs only, none in the dev container.
    const gpuBar = async (target, mode) => {
      await page.selectOption("#plan-target", target);
      await page.selectOption("#plan-mode", mode);
      return page.$$eval('#plan-memory-bars [data-place="gpu"]', (bars) => bars.length);
    };
    for (const mode of ["run", "gradient", "invert"]) {
      assert.equal(await gpuBar("ssh", mode), 1, mode);
      assert.equal(await gpuBar("here", mode), 1, mode);
      assert.equal(await gpuBar("mac", mode), mode === "run" ? 1 : 0, mode);
      assert.equal(await gpuBar("devcontainer", mode), 0, mode);
    }
    await page.selectOption("#plan-mode", "run");
    // Each machine's name fits its select.
    for (const id of await page.$$eval("#plan-profile option", (options) => options.map((o) => o.value))) {
      await page.selectOption("#plan-profile", id);
      const [text, room] = await page.$eval("#plan-profile", (select) => {
        const ctx = document.createElement("canvas").getContext("2d");
        ctx.font = getComputedStyle(select).font;
        return [ctx.measureText(select.selectedOptions[0].text).width, select.clientWidth - 36];
      });
      assert.ok(text <= room, `${id}: ${text} px of words in ${room} px`);
    }
  }),
);

test("a plan that traps the page's WebAssembly says why in words, and the page plans and bundles after", SLOW, () =>
  withPage("plan-trap", { allow: /panicked at|capacity overflow/ }, async (page) => {
    await lib.waitReady(page);
    const toml = await page.inputValue("#editor");
    // A billion receivers: the plan lists them, more than 32-bit WebAssembly can address.
    const many = toml.replace(/^count = \d+/m, "count = 1000000000");
    assert.notEqual(many, toml);
    await page.click("#tab-settings");
    await page.fill("#editor", many);
    await page.click("#tab-plan");
    await lib.waitUntil(page, "the plan's error", () => !document.querySelector("#plan-error").hidden);
    const words = /^too large for the page's WebAssembly \((capacity overflow|out of the 4 GiB it can address)\); it has been started afresh$/;
    assert.match(await page.textContent("#plan-error-text"), words);
    assert.match(await page.textContent("#memory-why"), words);
    await page.click("#download-bundle");
    await lib.waitUntil(page, "the bundle's error", () => !document.querySelector("#bundle-error").hidden);
    assert.match(await page.textContent("#bundle-error"), /^No bundle: too large for the page's WebAssembly/);
    await typeAndPlan(page, toml.replace("points = [101, 1, 67]", "points = [121, 1, 67]"), [121, 1, 67]);
    assert.ok(await page.isHidden("#plan-error"));
    const download = page.waitForEvent("download");
    await page.click("#download-bundle");
    assert.match((await download).suggestedFilename(), /\.zip$/);
  }),
);

test("the bundle is a zip of the configuration, the model files it names at their paths, and run.sh", SLOW, () =>
  withPage("plan-bundle", { query: "?example=marmousi2-central" }, async (page) => {
    await lib.waitReady(page);
    if ((await page.inputValue("#example")) !== "marmousi2-central.toml") return;
    await page.click("#tab-plan");
    await page.selectOption("#plan-target", "ssh");
    const { name, entries } = await downloadBundle(page);
    assert.equal(name, "marmousi2-central.zip");
    const dir = "marmousi2-central/";
    assert.deepEqual(Object.keys(entries).sort(), [
      `${dir}README.md`,
      `${dir}marmousi2-central.toml`,
      `${dir}marmousi2/25m-central/rho.npy`,
      `${dir}marmousi2/25m-central/vp.npy`,
      `${dir}marmousi2/25m-central/vs.npy`,
      `${dir}run.sh`,
    ]);
    assert.equal(new TextDecoder().decode(entries[`${dir}marmousi2-central.toml`]), await page.inputValue("#editor"));
    for (const file of ["vp.npy", "vs.npy", "rho.npy"]) {
      assert.deepEqual(Buffer.from(entries[`${dir}marmousi2/25m-central/${file}`]), await served25m(file), file);
    }
    const script = new TextDecoder().decode(entries[`${dir}run.sh`]);
    assert.match(script, /^#!\/usr\/bin\/env bash\n/);
    // The steps chosen: over SSH, in tmux.
    assert.ok(script.split("\n").some((l) => l.includes("tmux new -d") && l.includes("vibe-rations run")), script);
    assert.match(new TextDecoder().decode(entries[`${dir}README.md`]), /^# marmousi2-central\n/);
  }),
);

/// Marmousi2's 2D section as the visitor's own: a configuration naming its files in mine/, and
/// the three files as they would pick them (by their names alone).
async function yourSection() {
  const toml = (await readFile(new URL("../../examples/marmousi2-2d.toml", import.meta.url), "utf8")).replaceAll("marmousi2/25m-central/", "mine/");
  const npys = await Promise.all(["vp.npy", "vs.npy", "rho.npy"].map(async (name) => ({ name, buffer: await served25m(name) })));
  return npys.every((f) => f.buffer) ? { toml, npys } : null;
}

test("a configuration opened with its model files is set up from them, and bundled with them", SLOW, () =>
  withPage("open-files", {}, async (page) => {
    await lib.waitReady(page);
    const yours = await yourSection();
    if (!yours) return;
    // Nothing of the visitor's is fetched from the page's server.
    const fetched = [];
    page.on("request", (r) => /\/examples\/mine\//.test(r.url()) && fetched.push(r.url()));
    const mark = await lib.statusMark(page);
    await page.setInputFiles("#open-files", [
      ...yours.npys.map(({ name, buffer }) => ({ name, mimeType: "application/octet-stream", buffer })),
      { name: "my section.toml", mimeType: "text/plain", buffer: Buffer.from(yours.toml) },
    ]);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.equal(await page.inputValue("#example"), "opened:my section.toml");
    assert.equal(await page.$eval("#example", (s) => s.selectedOptions[0].parentElement.label), "Yours");
    assert.equal(await page.inputValue("#command-file"), "my section.toml");
    assert.equal(await page.inputValue("#editor"), yours.toml);
    assert.match(await page.textContent("#info"), /241 × 1 × 141 nodes/);
    assert.equal(await page.textContent("#opened-names"), "Your model files: mine/vp.npy, mine/vs.npy, mine/rho.npy");
    await lib.waitUntil(page, "the memory line", () => /^Memory: [\d.]+ MiB of the browser's/.test(document.querySelector("#memory-total").textContent));
    const { name, entries } = await downloadBundle(page);
    assert.equal(name, "my section.zip");
    assert.deepEqual(Object.keys(entries).sort(), [
      "my-section/README.md",
      "my-section/mine/rho.npy",
      "my-section/mine/vp.npy",
      "my-section/mine/vs.npy",
      "my-section/my section.toml",
      "my-section/run.sh",
    ]);
    assert.deepEqual(Buffer.from(entries["my-section/mine/vs.npy"]), yours.npys[1].buffer);
    assert.deepEqual(fetched, []);
    // The list's own examples are still sized, the visitor's left alone.
    await page.focus("#example");
    await lib.waitUntil(page, "the examples sized", () =>
      [...document.querySelectorAll("#example option")].filter((o) => !o.value.startsWith("opened:")).every((o) => / nodes( · |$)/.test(o.textContent)),
    );
  }),
);

test("a configuration dropped on the page is opened; its model files dropped later set it up", SLOW, () =>
  withPage("drop-files", { expectError: true, allow: /\/examples\/mine\/vp\.npy/ }, async (page) => {
    await lib.waitReady(page);
    const yours = await yourSection();
    if (!yours) return;
    /// Drops files ({name, text} or {name, bytes}) on the page's middle, as a file manager does.
    const drop = (list) =>
      page.evaluate(async (list) => {
        const transfer = new DataTransfer();
        for (const { name, text, bytes } of list) transfer.items.add(new File([text ?? new Uint8Array(bytes)], name));
        const target = document.querySelector("#views");
        target.dispatchEvent(new DragEvent("dragenter", { dataTransfer: transfer, bubbles: true, cancelable: true }));
        const shown = !document.querySelector("#drop").hidden;
        target.dispatchEvent(new DragEvent("dragover", { dataTransfer: transfer, bubbles: true, cancelable: true }));
        const taken = !target.dispatchEvent(new DragEvent("drop", { dataTransfer: transfer, bubbles: true, cancelable: true }));
        return { shown, taken, hidden: document.querySelector("#drop").hidden };
      }, list);
    let mark = await lib.statusMark(page);
    // The configuration alone: its files aren't the page's to fetch.
    assert.deepEqual(await drop([{ name: "my section.toml", text: yours.toml }]), { shown: true, taken: true, hidden: true });
    await lib.waitStatus(page, "Configuration error", { since: mark, error: true });
    assert.match(await page.textContent("#error"), /fetching the model file mine\/vp\.npy: 404 Not Found; open it with the configuration \(Open files…\)/);
    await lib.waitUntil(page, "the memory line's error", () => document.querySelector("#memory").dataset.error === "true");
    assert.match(await page.textContent("#memory-total"), /mine\/vp\.npy/);
    // Its files dropped after it: set up.
    mark = await lib.statusMark(page);
    await drop(yours.npys.map(({ name, buffer }) => ({ name, bytes: [...buffer] })));
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    assert.match(await page.textContent("#info"), /241 × 1 × 141 nodes/);
    await lib.waitUntil(page, "the memory line", () => document.querySelector("#memory").dataset.error === "false");
  }),
);

/// The time step the run set up takes (the info panel's).
const setUpStep = (page) => page.$eval("#info", (e) => e.textContent.match(/Time step\s*([\d.]+ m?s)/)?.[1] ?? null);

/// Sets an example up from the list.
async function choose(page, example) {
  const mark = await lib.statusMark(page);
  await page.selectOption("#example", example);
  await lib.waitStatus(page, "Ready to run", { since: mark });
}

test("a model file opened over an example's is the run's, until the example is chosen again or it is forgotten", SLOW, () =>
  withPage("open-over-example", { query: "?example=marmousi2-2d", expectError: true }, async (page) => {
    await lib.waitReady(page);
    const served = await served25m("vp.npy");
    if (!served) return;
    const own = await setUpStep(page);
    assert.ok(own, await page.textContent("#info"));
    // Its own vp with every speed doubled: the stable step halves.
    const faster = Buffer.from(served);
    const view = new DataView(faster.buffer, faster.byteOffset, faster.length);
    for (let at = 10 + view.getUint16(8, true); at < faster.length; at += 4) view.setFloat32(at, 2 * view.getFloat32(at, true), true);
    const open = async (buffer, status = "Ready to run") => {
      const mark = await lib.statusMark(page);
      await page.setInputFiles("#open-files", [{ name: "vp.npy", mimeType: "application/octet-stream", buffer }]);
      await lib.waitStatus(page, status, { since: mark, error: status !== "Ready to run" });
    };
    await page.click("#tab-plan");
    await open(faster);
    // Set up again from it: the run is the plan's.
    const yours = await setUpStep(page);
    assert.notEqual(yours, own);
    await lib.waitUntil(page, "the plan of the faster model", (step) => document.querySelector("#plan-dt").textContent.startsWith(step), yours);
    assert.equal(await page.textContent("#opened-names"), "Your model files: marmousi2/25m-central/vp.npy");
    assert.equal(await page.isVisible("#changes"), false);
    // Another example, and this one again: its own model.
    await choose(page, "explosion-2d.toml");
    assert.equal(await page.isVisible("#opened"), false);
    await choose(page, "marmousi2-2d.toml");
    assert.equal(await setUpStep(page), own);
    await lib.waitUntil(page, "the plan of its own model", (step) => document.querySelector("#plan-dt").textContent.startsWith(step), own);
    // A file that isn't one: the run doesn't go on from the model before it, and forgotten, the
    // example's own sets it up.
    await open(Buffer.from("this is not an npy file at all, just text"), "Configuration error");
    assert.match(await page.textContent("#error"), /marmousi2\/25m-central\/vp\.npy: not an \.npy file/);
    const mark = await lib.statusMark(page);
    await page.click("#forget-files");
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    assert.equal(await setUpStep(page), own);
    assert.equal(await page.isVisible("#opened"), false);
  }),
);

test("model files the configuration doesn't name are left, and a long list of them said in a line", SLOW, () =>
  withPage("open-many", { expectError: true }, async (page) => {
    await lib.waitReady(page);
    const files = Array.from({ length: 150 }, (_, i) => ({ name: `model-part-${String(i).padStart(3, "0")}.npy`, mimeType: "application/octet-stream", buffer: Buffer.alloc(64) }));
    files.push({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("hi") }, { name: "image.png", mimeType: "image/png", buffer: Buffer.from("x") });
    const tabs = await page.$eval("#tab-run", (t) => t.getBoundingClientRect().top);
    await page.setInputFiles("#open-files", files);
    await lib.waitUntil(page, "the word on them", () => !document.querySelector("#error").hidden);
    assert.equal(
      (await page.textContent("#error")).trim(),
      "Opened, with a word: notes.txt, image.png: not a configuration (.toml) or a model file (.npy); " +
        "model-part-000.npy, model-part-001.npy, model-part-002.npy, model-part-003.npy, model-part-004.npy and 145 more: left, as the configuration names no model file by that name",
    );
    // None kept: none listed as the visitor's.
    assert.equal(await page.isVisible("#opened"), false);
    // The tabs moved down by the note's few lines in the sidebar (170 px), not 2000.
    const moved = (await page.$eval("#tab-run", (t) => t.getBoundingClientRect().top)) - tabs;
    assert.ok(moved < 300, `the tabs moved down ${moved} px`);
  }),
);
