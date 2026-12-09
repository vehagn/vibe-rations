// What a screen reader is told (M7): every control and picture has a name in Playwright's
// accessibility snapshot, on every tab, in the 3D view and once an inversion and a trace are
// shown; the sliders say what their position means; a tab controls the panel it shows. The
// keyboard's way through the tabs is robust.test.mjs's.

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

const withPage = (name, options, check) => lib.withPage(browser, server.url, name, options, check);

/// The roles a visitor acts on or looks at, which need a name.
const NAMED = /^(\s*)- (button|textbox|checkbox|combobox|slider|spinbutton|radio|tab|switch|img|link|listbox|searchbox)(?=$|:| \[)/;

/// The lines of the page's accessibility snapshot for things that need a name and have none.
/// The rows of the Settings tab's tables (layers, spheres) are left out: naming their inputs
/// and remove buttons is the form's half of M7 (form.js).
async function unnamed(page) {
  const lines = (await page.locator("body").ariaSnapshot()).split("\n");
  const out = [];
  let table = null; // the indentation of the table being skipped
  for (const line of lines) {
    const indent = line.search(/\S/);
    if (table !== null && indent > table) continue;
    table = null;
    if (/^\s*- table\b/.test(line)) {
      table = indent;
      continue;
    }
    if (NAMED.test(line)) out.push(line.trim());
  }
  return out;
}

test("every control and picture has a name, on every tab and in 3D", SLOW, () =>
  withPage("named", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    for (const tab of ["run", "settings", "fwi", "plan"]) {
      await page.click(`#tab-${tab}`);
      assert.equal(await page.getAttribute(`#tab-${tab}`, "aria-controls"), `panel-${tab}`);
      assert.ok(await page.isVisible(`#panel-${tab}`));
      assert.deepEqual(await unnamed(page), [], `on the ${tab} tab`);
    }
    // The picture is named by what its title says, and the sliders by what they move.
    await page.click("#tab-run");
    const section = page.getByRole("img", { name: /vertical velocity \(vz\) on the xz plane at y = 160 m/ });
    assert.equal(await section.getAttribute("id"), "section");
    assert.equal(await page.getAttribute("#position", "aria-valuetext"), "y = 160 m");
    assert.equal(await page.getByRole("slider", { name: "Position" }).getAttribute("id"), "position");
    await page.fill("#gain", "1");
    await page.dispatchEvent("#gain", "input");
    assert.equal(await page.getAttribute("#gain", "aria-valuetext"), "×2");
    // In 3D: the slices' sliders, and the box.
    await page.click('label:has(> input[name="plane"][value="3d"])');
    await lib.waitUntil(page, "the box", () => document.querySelector("#section").tabIndex === 0);
    assert.deepEqual(await unnamed(page), [], "in 3D");
    assert.match(await page.getAttribute("#at-z", "aria-valuetext"), /^depth \d+ m$/);
  }),
);

test("an inversion's pictures and a trace have names too", SLOW, () =>
  withPage("named-inversion", {}, async (page) => {
    await lib.waitReady(page);
    let mark = await lib.statusMark(page);
    await lib.applyConfig(page, fixture("tiny.toml"));
    await lib.waitStatus(page, "Ready to run", { since: mark });
    // A trace of the gather, clicked.
    await page.click("#tab-run");
    mark = await lib.statusMark(page);
    await page.click("#run");
    await lib.waitStatus(page, "Done", { since: mark });
    const gather = await page.$eval("#gather", (c) => {
      const b = c.getBoundingClientRect();
      return [b.left + b.width / 2, b.top + b.height / 2];
    });
    await page.mouse.click(...gather);
    await page.waitForSelector("#trace-panel:not([hidden])");
    // The gradient: the inversion's picture and its misfit.
    await page.click("#tab-fwi");
    mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inversion done", { since: mark });
    await page.waitForSelector("#inversion-panel:not([hidden])");
    assert.deepEqual(await unnamed(page), []);
    for (const id of ["gather", "trace", "inversion"]) {
      const name = await page.$eval(`#${id}`, (c) =>
        c
          .getAttribute("aria-labelledby")
          .split(" ")
          .map((i) => document.getElementById(i).textContent)
          .join(" "),
      );
      assert.ok(name.trim().length > 3, `#${id} is named "${name}"`);
    }
  }),
);
