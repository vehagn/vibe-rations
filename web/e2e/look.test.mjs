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

/// Keeps a log of what each canvas has drawn since it was last cleared whole (`__drawn[id]`):
/// texts with their boxes in CSS pixels, and the marks (filled paths) with where they were
/// put and their colour. Run before the page loads (`addInitScript`).
const recordDrawing = () => {
  window.__drawn = {};
  const P = CanvasRenderingContext2D.prototype;
  const { clearRect, fillText, fill } = P;
  const log = (ctx) => (window.__drawn[ctx.canvas.id] ??= []);
  P.clearRect = function (x, y, ...rest) {
    if (x === 0 && y === 0) window.__drawn[this.canvas.id] = [];
    return clearRect.call(this, x, y, ...rest);
  };
  P.fillText = function (text, x, y, ...rest) {
    const t = this.getTransform();
    const m = this.measureText(text);
    const corners = [
      [x - m.actualBoundingBoxLeft, y - m.actualBoundingBoxAscent],
      [x + m.actualBoundingBoxRight, y - m.actualBoundingBoxAscent],
      [x - m.actualBoundingBoxLeft, y + m.actualBoundingBoxDescent],
      [x + m.actualBoundingBoxRight, y + m.actualBoundingBoxDescent],
    ].map(([u, v]) => new DOMPoint(u, v).matrixTransform(t));
    const dpr = devicePixelRatio;
    const xs = corners.map((c) => c.x / dpr);
    const ys = corners.map((c) => c.y / dpr);
    log(this).push({
      kind: "text",
      text: String(text),
      align: this.textAlign,
      rotated: Math.abs(t.b) > 1e-9,
      box: { left: Math.min(...xs), right: Math.max(...xs), top: Math.min(...ys), bottom: Math.max(...ys) },
    });
    return fillText.call(this, text, x, y, ...rest);
  };
  P.fill = function (path, ...rest) {
    if (path instanceof Path2D) {
      const t = this.getTransform();
      log(this).push({ kind: "mark", colour: this.fillStyle, x: t.e / devicePixelRatio, y: t.f / devicePixelRatio });
    }
    return fill.call(this, path, ...rest);
  };
};

/// What a canvas has drawn since it was last cleared (recordDrawing).
const drawn = (page, id) => page.evaluate((id) => window.__drawn[id] ?? [], id);

/// Waits until the section's picture is drawn: its time is written as it is (app.js's
/// drawSection), in the same turn.
const waitPicture = (page) => lib.waitUntil(page, "the section's picture", () => document.querySelector("#section-time").textContent !== "");

/// WCAG's contrast ratio of two sRGB colours, [r, g, b] from 0 to 255.
function contrast(a, b) {
  const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const lum = ([r, g, b]) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/// The section canvas's pixels within `r` of a point (CSS pixels), [r, g, b, alpha] each.
const pixelsAround = (page, { x, y }, r) =>
  page.evaluate(
    ({ x, y, r }) => {
      const canvas = document.querySelector("#section");
      const s = canvas.width / canvas.getBoundingClientRect().width;
      const [x0, y0] = [Math.max(0, Math.round((x - r) * s)), Math.max(0, Math.round((y - r) * s))];
      const size = Math.round(2 * r * s);
      const { data } = canvas.getContext("2d").getImageData(x0, y0, size, size);
      const out = [];
      for (let i = 0; i < data.length; i += 4) out.push([data[i], data[i + 1], data[i + 2], data[i + 3]]);
      return out;
    },
    { x, y, r },
  );

/// The page's panel colour, [r, g, b].
const panelColour = (page) =>
  page.evaluate(() => {
    const probe = document.createElement("i");
    probe.style.color = "var(--panel)";
    document.body.append(probe);
    const rgb = getComputedStyle(probe).color.match(/\d+/g).slice(0, 3).map(Number);
    probe.remove();
    return rgb;
  });

/// Sets tiny.toml up, runs it to step 40 and pauses it.
async function pausedTiny(page) {
  await lib.waitReady(page);
  const mark = await lib.statusMark(page);
  await lib.applyConfig(page, tiny);
  await lib.waitStatus(page, "Ready to run", { since: mark });
  await page.click("#tab-run");
  await lib.runTo(page, 40);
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
    await waitPicture(page);
    // Ready: the big button in the middle says what to do.
    assert.ok(await page.isVisible("#play-overlay"));
    const ready = await pictureUnder(page, "#play-overlay");
    assert.ok(ready > 0.9, `the play button is over ${(100 * ready).toFixed(0)}% picture before the run`);
    // Paused, the picture is what one paused for: the button keeps to the margin.
    await lib.runTo(page, 100, { press: () => page.click("#play-overlay") });
    assert.ok(await page.isVisible("#play-overlay"));
    assert.equal(await page.getAttribute("#play-overlay", "aria-label"), "Resume");
    const paused = await pictureUnder(page, "#play-overlay");
    assert.ok(paused < 0.05, `the paused run's play button covers ${(100 * paused).toFixed(0)}% picture`);
    // Still inside the figure, and it resumes.
    const [button, stage] = await Promise.all([box(page, "#play-overlay"), box(page, ".stage")]);
    assert.ok(button.left >= stage.left && button.bottom <= stage.bottom, "the play button is outside the picture's frame");
    const mark = await lib.statusMark(page);
    await page.click("#play-overlay");
    await lib.waitStatus(page, "Running", { since: mark });
  }),
);

const SOURCE = "#f5b400";
const RECEIVER = "#1f8a4c";

test("the source's star stands out on a white picture, and receivers have no white edges on a dark one", SLOW, async () => {
  // Light, before the run: the 2D explosion's section is white around its source.
  await withPage("marks-light", { prepare: (page) => page.addInitScript(recordDrawing) }, async (page) => {
    await lib.waitReady(page);
    await waitPicture(page);
    const star = (await drawn(page, "section")).find((d) => d.kind === "mark" && d.colour === SOURCE);
    assert.ok(star, "no source drawn");
    const panel = await panelColour(page);
    // WCAG 1.4.11: a mark needs 3:1 against what is around it; yellow alone has 1.8:1.
    const best = Math.max(...(await pixelsAround(page, star, 11)).filter((p) => p[3] === 255).map((p) => contrast(p, panel)));
    assert.ok(best >= 3, `the star's strongest contrast with the white picture is ${best.toFixed(2)}:1`);
  });
  // Dark: receivers outlined in white made a white zigzag along the surface.
  await withPage("marks-dark", { context: { colorScheme: "dark" }, prepare: (page) => page.addInitScript(recordDrawing) }, async (page) => {
    await lib.waitReady(page);
    await waitPicture(page);
    const receivers = (await drawn(page, "section")).filter((d) => d.kind === "mark" && d.colour === RECEIVER);
    assert.ok(receivers.length > 2, "no receivers drawn");
    const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    const lum = ([r, g, b]) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let light = 0;
    for (const r of receivers) light += (await pixelsAround(page, r, 6)).filter((p) => p[3] > 128 && lum(p) > 0.4).length;
    assert.equal(light, 0, `${light} light pixels around the receivers on a dark page`);
  });
});

for (const scheme of ["light", "dark"]) {
  test(`the key's marks are its words' size and on their line, its shades outlined at 3:1 (${scheme})`, SLOW, () =>
    withPage(`key-${scheme}`, { context: { colorScheme: scheme } }, async (page) => {
      await lib.waitReady(page);
      await lib.runTo(page, 50);
      await lib.waitUntil(page, "the key", () => !document.querySelector("#key").hidden);
      const items = await page.$$eval("#key li", (items) =>
        items.map((li) => {
          const mark = li.querySelector("svg path, .swatch");
          const r = mark.getBoundingClientRect();
          const words = document.createRange();
          words.selectNodeContents(li.lastChild);
          const t = words.getBoundingClientRect();
          const rgb = (c) => c.match(/[\d.]+/g).map(Number);
          const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
          const lum = ([r, g, b]) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
          const ratio = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
          const panel = rgb(getComputedStyle(li.closest(".panel")).backgroundColor);
          const outline = mark.classList.contains("swatch") ? ratio(rgb(getComputedStyle(mark).borderTopColor), panel) : null;
          return { text: li.textContent, width: r.width, height: r.height, off: r.top + r.height / 2 - (t.top + t.height / 2), line: t.height, outline };
        }),
      );
      assert.ok(items.some((i) => i.text === "receivers"), JSON.stringify(items));
      for (const i of items) {
        // As tall as most of its line (the receivers' triangle was 5.6 px of 15), and on it
        // (it sat a pixel above it).
        assert.ok(i.height >= 0.6 * i.line && i.width >= 0.6 * i.line, `${i.text}: ${i.width.toFixed(1)} × ${i.height.toFixed(1)} px beside a ${i.line} px line`);
        assert.ok(Math.abs(i.off) <= 0.75, `${i.text}: ${i.off.toFixed(2)} px off its words' middle`);
        if (i.outline !== null) assert.ok(i.outline >= 3, `${i.text}: outlined at ${i.outline.toFixed(2)}:1`);
      }
    }),
  );
}

test("on a phone the receivers' marks stay apart, the line's ends marked", SLOW, () =>
  withPage(
    "marks-phone",
    { context: { ...lib.playwright().devices["iPhone 13"], deviceScaleFactor: 1 }, prepare: (page) => page.addInitScript(recordDrawing) },
    async (page) => {
      await lib.waitReady(page);
      await waitPicture(page);
      const receivers = (await drawn(page, "section")).filter((d) => d.kind === "mark" && d.colour === RECEIVER);
      assert.ok(receivers.length > 2, "no receivers drawn");
      for (let i = 1; i < receivers.length; i++) {
        const gap = Math.hypot(receivers[i].x - receivers[i - 1].x, receivers[i].y - receivers[i - 1].y);
        assert.ok(gap >= 8, `receivers ${i - 1} and ${i} drawn ${gap.toFixed(1)} px apart, under marks 8 px wide`);
      }
      // The line still spans what it spans: 0 to 1000 m of the 2D explosion's 1200.
      const info = await page.evaluate(() => document.querySelector("#info").textContent);
      assert.match(info, /101 × 1 × 67/);
      const xs = receivers.map((r) => r.x);
      const section = await box(page, "#section");
      assert.ok(Math.max(...xs) - Math.min(...xs) > 0.5 * section.width, "the receivers' line lost its ends");
    },
  ),
);

/// What is wrong with the axes a canvas drew, from its drawing log: tick labels with units of
/// their own rather than numbers under a title that gives the unit, a y axis's title away from
/// its labels, and labels on each other. `titles` matches what the axes' titles must read.
function axesProblems(texts, titles) {
  const problems = [];
  const yTitle = texts.find((t) => t.rotated);
  const yTicks = texts.filter((t) => !t.rotated && t.align === "right");
  const centred = texts.filter((t) => !t.rotated && t.align === "center");
  if (!yTitle || !yTicks.length || centred.length < 2) return [`no axes drawn: ${JSON.stringify(texts.map((t) => t.text))}`];
  // The x axis's title is under its labels.
  const xTitle = centred.reduce((a, b) => (b.box.top > a.box.top ? b : a));
  const xTicks = centred.filter((t) => t !== xTitle);
  for (const t of [...xTicks, ...yTicks]) if (!/^−?\d+(\.\d+)?$/.test(t.text)) problems.push(`the tick "${t.text}" isn't a number`);
  for (const t of [xTitle, yTitle]) if (!titles.test(t.text)) problems.push(`the axis title "${t.text}"`);
  const gap = Math.min(...yTicks.map((t) => t.box.left)) - yTitle.box.right;
  if (!(gap > 0 && gap <= 16)) problems.push(`the y axis's title is ${gap.toFixed(0)} px from its widest label`);
  const near = (a, b) => a.left < b.right + 1 && b.left < a.right + 1 && a.top < b.bottom + 1 && b.top < a.bottom + 1;
  for (const [i, a] of texts.entries()) {
    for (const b of texts.slice(i + 1)) if (near(a.box, b.box)) problems.push(`"${a.text}" touches "${b.text}"`);
  }
  return problems;
}

test("each axis has one unit, in its title beside its labels, and no label touches another", SLOW, () =>
  withPage("axes", { prepare: (page) => page.addInitScript(recordDrawing) }, async (page) => {
    await lib.waitReady(page);
    const examples = await page.$$eval("#example option", (os) => os.map((o) => o.value));
    // A small one, one wider than 2 km (layered-2d: 6 km by 2), Marmousi2's 2D section where
    // the build has it (3.5 km deep), and a 3D one on its surface plane.
    for (const file of ["explosion-2d.toml", "layered-2d.toml", "marmousi2-2d.toml", "layered.toml"]) {
      if (!examples.includes(file)) continue;
      if ((await page.inputValue("#example")) !== file) {
        const mark = await lib.statusMark(page);
        await page.selectOption("#example", file);
        await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 120_000 });
      }
      // Its own picture, not the one before it: the title, written once it is drawn, names it.
      const name = { "explosion-2d.toml": "Explosion 2D", "layered-2d.toml": "Layered 2D", "marmousi2-2d.toml": "Marmousi2 2D", "layered.toml": "Layered 3D" }[file];
      await lib.waitUntil(page, `${name}'s section`, (name) => document.querySelector("#section-title").textContent.startsWith(`${name} ·`), name);
      const texts = (await drawn(page, "section")).filter((d) => d.kind === "text");
      assert.deepEqual(axesProblems(texts, /^(x|y|depth) \((m|km)\)$/), [], `${file}'s section`);
    }
    // The gather's time axis, in seconds, and the receivers' offset from the source.
    await lib.waitUntil(page, "the gather's axes", () => (window.__drawn.gather ?? []).some((d) => d.rotated));
    const texts = (await drawn(page, "gather")).filter((d) => d.kind === "text");
    assert.deepEqual(axesProblems(texts, /^(offset \((m|km)\)|time \(s\))$/), [], "the gather");
  }),
);

test("on a phone the section's axes keep their labels apart too", SLOW, () =>
  withPage(
    "axes-phone",
    { context: { ...lib.playwright().devices["iPhone 13"], deviceScaleFactor: 1 }, prepare: (page) => page.addInitScript(recordDrawing) },
    async (page) => {
      await lib.waitReady(page);
      await waitPicture(page);
      const texts = (await drawn(page, "section")).filter((d) => d.kind === "text");
      assert.deepEqual(axesProblems(texts, /^(x|depth) \((m|km)\)$/), []);
    },
  ),
);

/// What is wrong with a 3D view's axes, drawn as `texts` on a canvas `size` [width, height] CSS
/// pixels: each axis named at most once (an axis seen end on has none), two at least, every
/// other label a number, none touching another, none off the canvas.
function boxAxesProblems(texts, [width, height]) {
  const problems = [];
  const title = /^(x|y|depth) \((m|km)\)$/;
  const names = texts.filter((t) => title.test(t.text)).map((t) => t.text.split(" ")[0]);
  if (new Set(names).size !== names.length) problems.push(`an axis named twice: ${names}`);
  if (names.length < 2) problems.push(`axes named: ${names}`);
  for (const t of texts) {
    if (!title.test(t.text) && !/^−?\d+(\.\d+)?$/.test(t.text)) problems.push(`the label "${t.text}" isn't a number`);
    const b = t.box;
    if (b.left < 0 || b.top < 0 || b.right > width || b.bottom > height) problems.push(`"${t.text}" is off the canvas`);
  }
  const near = (a, b) => a.left < b.right + 1 && b.left < a.right + 1 && a.top < b.bottom + 1 && b.top < a.bottom + 1;
  for (const [i, a] of texts.entries()) {
    for (const b of texts.slice(i + 1)) if (near(a.box, b.box)) problems.push(`"${a.text}" touches "${b.text}"`);
  }
  return problems;
}

test("in 3D each axis is named along its edge, its labels apart and on the canvas, however the box is turned", SLOW, async () => {
  for (const [name, context] of [
    ["laptop", {}],
    ["phone", { ...lib.playwright().devices["iPhone 13"], deviceScaleFactor: 1 }],
  ]) {
    await withPage(`box-axes-${name}`, { context, prepare: (page) => page.addInitScript(recordDrawing) }, async (page) => {
      await lib.waitReady(page);
      const mark = await lib.statusMark(page);
      await lib.applyConfig(page, tiny);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await page.click("#tab-run");
      await page.click('label:has(> input[name="plane"][value="3d"])');
      await lib.waitUntil(page, "the 3D view", () => / on slices through /.test(document.querySelector("#section-title").textContent));
      await page.focus("#section");
      const size = await page.$eval("#section", (c) => [c.getBoundingClientRect().width, c.getBoundingClientRect().height]);
      // From the start, then turned round in steps of 45°, then from high above and from below.
      const turns = [[], ...Array(7).fill(Array(9).fill("ArrowLeft")), Array(8).fill("ArrowDown"), Array(18).fill("ArrowUp")];
      for (const [i, keys] of turns.entries()) {
        for (const key of keys) await page.keyboard.press(key);
        await lib.sleep(120);
        const texts = (await drawn(page, "section")).filter((d) => d.kind === "text");
        assert.deepEqual(boxAxesProblems(texts, size), [], `${name}, turn ${i}`);
      }
      // The readout, wider in 3D than either side of the pointer on a phone, stays on the
      // picture wherever the pointer is over the box.
      await page.keyboard.press("Home");
      await page.locator("#section").scrollIntoViewIfNeeded();
      const canvas = await page.$eval("#section", (c) => c.getBoundingClientRect().toJSON());
      let shown = 0;
      const steps = (n) => Array.from({ length: n }, (_, i) => (i + 0.5) / n);
      for (const fx of steps(9)) {
        for (const fy of steps(7)) {
          await page.mouse.move(canvas.x + canvas.width * fx, canvas.y + canvas.height * fy);
          await lib.sleep(40);
          const out = await page.$eval("#readout", (o) => (o.hidden ? null : o.getBoundingClientRect().toJSON()));
          if (!out) continue;
          shown += 1;
          const inside = out.left >= canvas.left - 0.5 && out.right <= canvas.right + 0.5 && out.top >= canvas.top - 0.5 && out.bottom <= canvas.bottom + 0.5;
          assert.ok(inside, `${name}: the readout at ${fx}, ${fy} is off the picture: ${JSON.stringify(out)} in ${JSON.stringify(canvas)}`);
        }
      }
      assert.ok(shown >= 10, `${name}: the readout showed over ${shown} points of 63`);
    });
  }
});

test("a first look says what the picture is: the example and its field in words, and its time", SLOW, () =>
  withPage("first-words", {}, async (page) => {
    await lib.waitReady(page);
    // Not "3D" alone over a 2D run.
    assert.match(await page.textContent(".brand p"), /\b2D\b/);
    await lib.waitUntil(page, "the section's title", () => document.querySelector("#section-title").textContent !== "Wavefield");
    assert.equal(await page.textContent("#section-title"), "Explosion 2D · vertical velocity (vz) on the x–z plane");
    assert.equal(await page.textContent("#section-time"), "t = 0.000 s");
    // The time is the picture's, live and in the replay.
    await lib.runTo(page, 200);
    const live = parseFloat((await page.textContent("#section-time")).slice(4));
    assert.ok(live > 0.1, `the picture's time reads ${live} s at step 200 or later`);
    assert.equal((await page.textContent("#stat-time")).split(" /")[0], live.toFixed(3));
    await page.$eval("#scrub", (input) => {
      input.value = "0";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    assert.equal(await page.textContent("#section-time"), "t = 0.000 s");
    // On a wide screen what to look for is under the picture, whole, and the sidebar's copy
    // steps aside (it took the first screen, and the tabs opened below a laptop's fold).
    assert.ok(await page.isVisible("#section-look"));
    assert.ok(await page.isVisible("#section-look-rest"));
    assert.match(await page.innerText("#section-look"), /from the source; where it meets the free surface .* hyperbola\.$/s);
    assert.ok(await page.isHidden("#example-look"));
    // So on a 1280 × 800 laptop the Settings tab's first group starts on the first screen.
    await page.click("#tab-settings");
    const grid = await page.$eval("#settings legend", (l) => l.getBoundingClientRect().bottom + scrollY);
    assert.ok(grid <= 800, `the Settings tab's first group ends at ${grid} px`);
  }),
);

test("on a phone the first screen says what to look for, under the picture", SLOW, () =>
  withPage("first-words-phone", { context: { ...lib.playwright().devices["iPhone 13"], deviceScaleFactor: 1 } }, async (page) => {
    await lib.waitReady(page);
    assert.ok(await page.isVisible("#section-look"));
    assert.match(await page.textContent("#section-look-text"), /^the P wave's circle growing from the source$/);
    // Above the run bar on the first screen, with the title.
    const [look, bar, title] = await Promise.all([box(page, "#section-look"), box(page, "#run-bar"), box(page, "#section-title")]);
    assert.ok(look.bottom <= bar.top, `"Look for" ends at ${look.bottom}, under the run bar at ${bar.top}`);
    assert.match(await page.textContent("#section-title"), /^Explosion 2D · vertical velocity/);
    assert.ok(title.top >= 0 && title.bottom <= bar.top);
  }),
);

test("on a laptop's screen the gather is on the first screen, beside the section", SLOW, async () => {
  // The 2D explosion's gather, as it plays by itself: wholly on the first screen, its axis
  // the receivers' offset from the source. Narrower, it goes under the section, and starts
  // on the first screen (30% of it there).
  for (const viewport of [
    { width: 1440, height: 900 },
    { width: 1366, height: 768 },
    { width: 1100, height: 800 },
  ]) {
    await withPage(`gather-fold-${viewport.width}`, { viewport, autoplay: true, prepare: (page) => page.addInitScript(recordDrawing) }, async (page) => {
      await lib.waitReady(page);
      // Measured in the page once the scale, the key and the gather's axes are drawn, while
      // the run plays: done (or paused), the replay's controls sit under the section and the
      // gather starts lower (at 1100 × 800, 18% of it on the first screen against 35%), and a
      // slow page measured a request at a time found the paced run over (23% in CI, twice).
      const measured = await lib.waitUntil(page, "the scale, the key and the gather's axes", () => {
        if (document.querySelector("#section-legend").hidden || document.querySelector("#key").hidden) return null;
        if (!(window.__drawn.gather ?? []).some((d) => d.rotated)) return null;
        const box = (selector) => {
          const r = document.querySelector(selector).getBoundingClientRect();
          return { left: r.left, right: r.right, top: r.top + scrollY, bottom: r.bottom + scrollY, width: r.width, height: r.height };
        };
        return { gather: box("#gather"), section: box("#section"), playing: document.querySelector("#replay").hidden };
      });
      assert.ok(measured.playing, "the run was over before the gather was drawn");
      const { gather, section } = measured;
      const at = `at ${viewport.width} × ${viewport.height}`;
      if (viewport.width >= 1200) {
        assert.ok(gather.bottom <= viewport.height, `the gather ends at ${gather.bottom} ${at}`);
        assert.ok(gather.left >= section.right, `the gather isn't beside the section ${at}`);
        // The section still the larger.
        assert.ok(section.width > gather.width, `the section is ${section.width} px wide, the gather ${gather.width}`);
      } else {
        const shown = (viewport.height - gather.top) / gather.height;
        assert.ok(shown >= 0.3, `${(100 * shown).toFixed(0)}% of the gather is on the first screen ${at}`);
        assert.ok(gather.top >= section.bottom, `the gather isn't under the section ${at}`);
      }
      const texts = (await drawn(page, "gather")).filter((d) => d.kind === "text").map((d) => d.text);
      assert.ok(texts.includes("offset (m)"), `the gather's axes read ${JSON.stringify(texts)}`);
    });
  }
});

test("beside a laptop's controls the pictures stay in view as they scroll; a sphere too wide for its row is a card", SLOW, async () => {
  const sphere = tiny.replace(
    "[[source]]",
    "[[model.sphere]]\ncenter = [200.0, 200.0, 180.0]\nradius = 40.0\nvp = 2400.0\nvs = 1380.0\nrho = 2100.0\n\n[[source]]",
  );
  const NAMES = ["x (m)", "y (m)", "z (m)", "radius (m)", "vp (m/s)", "vs (m/s)", "ρ (kg/m³)", "qp", "qs", "none"];
  for (const viewport of [
    { width: 1280, height: 900 },
    { width: 1920, height: 1080 },
    { width: 390, height: 844 },
  ]) {
    await withPage(`sidebar-${viewport.width}`, { viewport }, async (page) => {
      const at = `at ${viewport.width} × ${viewport.height}`;
      await lib.waitReady(page);
      const mark = await lib.statusMark(page);
      await lib.applyConfig(page, sphere);
      await lib.waitStatus(page, "Ready to run", { since: mark });
      await page.evaluate(() => document.querySelector("#spheres").scrollIntoView({ block: "center" }));
      await lib.sleep(100);
      // A sphere: its nine numbers in three rows of four cells, each under its name, the
      // quality factors and the remove button the last, and wide enough for four digits (a
      // row of seven in the sidebar left 33 px each: "20" of 200).
      const cells = await page.$$eval("#spheres tbody td", (tds) =>
        tds.map((td) => {
          const input = td.querySelector("input")?.getBoundingClientRect();
          return { name: getComputedStyle(td, "::before").content.replace(/^"|"$/g, ""), width: input?.width, top: Math.round(td.getBoundingClientRect().top) };
        }),
      );
      assert.deepEqual(
        cells.map((c) => c.name),
        NAMES,
        `the sphere's cells are named ${JSON.stringify(cells.map((c) => c.name))} ${at}`,
      );
      for (const c of cells.slice(0, 9)) assert.ok(c.width >= 56, `${c.name}'s field is ${c.width} px wide ${at}`);
      assert.equal(new Set(cells.map((c) => c.top)).size, 3, `the sphere's cells are on rows ${JSON.stringify(cells.map((c) => c.top))} ${at}`);
      const views = await page.$eval("#views", (v) => ({ position: getComputedStyle(v).position, top: v.getBoundingClientRect().top }));
      if (viewport.width < 861) {
        // A phone has the pictures first and the controls under them: nothing beside them.
        assert.equal(views.position, "static", at);
        return;
      }
      // The sphere's fields are far down the controls, and the pictures still in view.
      const section = await page.$eval("#section", (c) => c.getBoundingClientRect().toJSON());
      assert.ok((await page.evaluate(() => scrollY)) > 300, `the page didn't scroll ${at}`);
      assert.ok(section.top >= 0 && section.bottom <= viewport.height, `the section is at ${section.top}–${section.bottom} ${at}`);
      // The Settings tab as wide as the Plan tab's where there is room, 440 px.
      if (viewport.width >= 1100) assert.equal((await box(page, "aside")).width, 440, at);
      // Taller than the window (an inversion and a trace under them, say), they scroll with
      // the page, so their foot can be reached.
      await page.evaluate(() => document.querySelector("#views").append(Object.assign(document.createElement("div"), { id: "tall", style: "height: 2000px" })));
      await lib.waitUntil(page, "the pictures scrolling", () => getComputedStyle(document.querySelector("#views")).position === "static");
      await page.evaluate(() => document.querySelector("#tall").remove());
      await lib.waitUntil(page, "the pictures staying", () => getComputedStyle(document.querySelector("#views")).position === "sticky");
    });
  }
});

test("a 2D run is 2D everywhere: one plane said, not offered, and the inversion's scale ticked", SLOW, () =>
  withPage("2d-everywhere", {}, async (page) => {
    await lib.waitReady(page);
    assert.match(await page.textContent("#info"), /2D plane strain/);
    // The View: no lone "xz" bar across the sidebar, the plane said instead.
    assert.ok(await page.isHidden("#planes"));
    assert.ok(await page.isVisible("#plane-2d"));
    // The inversion's picture: no planes across y, which are a node thick, nor a position
    // along y; its title says 2D, and its scale is the section's kind.
    await page.click("#tab-fwi");
    const mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 120_000 });
    await lib.waitUntil(page, "a picture of the gradient", () => !document.querySelector("#fwi-legend").hidden);
    assert.ok(await page.isHidden("#fwi-planes"), "the inversion offers planes across y");
    assert.ok(await page.isHidden("#fwi-position"), "the inversion offers a position along y");
    assert.equal(await page.textContent("#inversion-title"), "vs: −gradient, the way the misfit falls fastest, on the x–z plane, in 2D");
    const ticks = await page.$$eval("#fwi-legend-ticks span", (spans) => spans.map((s) => s.textContent));
    assert.equal(ticks.length, 5, JSON.stringify(ticks));
    assert.equal(ticks[2], "0");
    assert.equal(ticks[0], `−${ticks[4]}`);
    assert.match(await page.textContent("#fwi-legend-caption"), /^vs: red where faster would fit the data better, blue slower$/);
    // The model: viridis from its least to its largest speed, in m/s.
    await page.selectOption("#fwi-show", "model");
    await lib.waitUntil(page, "the model's scale", () => / m\/s$/.test(document.querySelector("#fwi-legend-ticks span:last-child")?.textContent ?? ""));
    assert.equal(await page.textContent("#fwi-legend-caption"), "vs in m/s");
  }),
);

test("an inversion too large for the page says so at the top of its tab, on a laptop and a phone", SLOW, async () => {
  for (const [name, context] of [
    ["laptop", { viewport: { width: 1366, height: 768 } }],
    ["phone", { ...lib.playwright().devices["iPhone 13"], deviceScaleFactor: 1 }],
  ]) {
    await withPage(`fwi-offer-${name}`, { query: "?example=explosion", context }, async (page) => {
      await lib.waitReady(page);
      await lib.applyTooLarge(page);
      await page.click("#tab-fwi");
      await lib.waitUntil(page, "the offer", () => !document.querySelector("#fwi-instead").hidden);
      // Scrolled as far as the tabs (a phone's are under the pictures), the offer is on the screen.
      await page.$eval(".tabs", (tabs) => tabs.scrollIntoView({ block: "start" }));
      const offer = await page.$eval("#fwi-instead", (e) => e.getBoundingClientRect().bottom);
      const end = await page.evaluate(() => (getComputedStyle(document.querySelector("#run-bar")).position === "fixed" ? document.querySelector("#run-bar").getBoundingClientRect().top : innerHeight));
      assert.ok(offer <= end, `the offer ends at ${offer}, below the screen's ${end}`);
      assert.ok(await page.isDisabled("#fwi-run"));
    });
  }
});

test("on a phone the words keep to their lines and the controls are a finger's size", SLOW, () =>
  withPage("phone-polish", { context: { ...lib.playwright().devices["iPhone 13"], deviceScaleFactor: 1 } }, async (page) => {
    await lib.waitReady(page);
    await lib.runTo(page, 200, { press: () => page.click("#run-bar-play") });
    await lib.waitUntil(page, "the replay", () => !document.querySelector("#replay").hidden);
    const lines = (selector) =>
      page.$eval(selector, (e) => Math.round(e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight)));
    // What the page is, and the gather's title, each on a line.
    assert.equal(await lines(".brand p"), 1, "the subtitle wraps");
    assert.equal(await lines("#gather-panel figcaption"), 1, "the gather's title wraps");
    // The scale's caption may wrap, but not inside "colour ∝ √|vz|".
    const tops = await page.$eval("#legend-caption", (caption) => {
      const text = caption.textContent;
      const at = (i) => {
        // The text node and offset holding character i.
        const walker = document.createTreeWalker(caption, NodeFilter.SHOW_TEXT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
          if (i < node.length) {
            const range = document.createRange();
            range.setStart(node, i);
            range.setEnd(node, i + 1);
            return Math.round(range.getBoundingClientRect().top);
          }
          i -= node.length;
        }
      };
      return [at(text.indexOf("colour")), at(text.indexOf("√"))];
    });
    assert.equal(tops[0], tops[1], "\"√|vz|\" is on a line of its own, apart from \"colour ∝\"");
    // Sliders, Loop, the check boxes' lines and summaries at least 32 px tall (16-20 before).
    const heights = await page.evaluate(() =>
      Object.fromEntries(
        ["#scrub", "#gain", "#loop", "#live", "#memory-total"].map((s) => {
          const e = document.querySelector(s);
          return [s, (e.type === "checkbox" ? e.closest("label") : e).getBoundingClientRect().height];
        }),
      ),
    );
    for (const [s, h] of Object.entries(heights)) assert.ok(h >= 30, `${s} is ${h.toFixed(0)} px tall: ${JSON.stringify(heights)}`);
    // The Plan tab's choices, Copy buttons and flags, and Open files…, at least 32 px (27 before).
    await page.click("#tab-plan");
    await page.click(".plan-flags summary");
    const plan = await page.evaluate(() =>
      Object.fromEntries(
        ["#plan-mode", "#plan-profile", "#commands button.copy", "#command-file", "#plan-threads", "#plan-out", "#open-button"].map((s) => [
          s,
          document.querySelector(s).getBoundingClientRect().height,
        ]),
      ),
    );
    for (const [s, h] of Object.entries(plan)) assert.ok(h >= 32, `${s} is ${h.toFixed(0)} px tall: ${JSON.stringify(plan)}`);
  }),
);

test("the play button stands out from the picture under it, on a light page and a dark one", SLOW, async () => {
  for (const colorScheme of ["light", "dark"]) {
    await withPage(`play-contrast-${colorScheme}`, { context: { colorScheme } }, async (page) => {
      await lib.waitReady(page);
      await waitPicture(page);
      assert.ok(await page.isVisible("#play-overlay"));
      // Its disc, laid over the picture's colour at its middle (WCAG 1.4.11: 3:1).
      const [disc, picture] = await page.evaluate(() => {
        const button = document.querySelector("#play-overlay");
        const canvas = document.querySelector("#section");
        const b = button.getBoundingClientRect();
        const c = canvas.getBoundingClientRect();
        const s = canvas.width / c.width;
        const at = (x, y) => [...canvas.getContext("2d").getImageData(Math.round(x * s), Math.round(y * s), 1, 1).data];
        const under = at(b.left + b.width / 2 - c.left, b.top + b.height / 2 - c.top);
        const [r, g, bl, a = 1] = getComputedStyle(button).backgroundColor.match(/[\d.]+/g).map(Number);
        return [[r, g, bl].map((v, i) => a * v + (1 - a) * under[i]), under.slice(0, 3)];
      });
      const ratio = contrast(disc, picture);
      assert.ok(ratio >= 3, `the play button's disc is ${ratio.toFixed(2)}:1 against the picture`);
    });
  }
});
