// The Settings form speaks plainly and every control is reachable and named (M7): each field's
// ⓘ help (help.js) opens and closes from the keyboard and describes its field, a command-line
// flag in it, or in a hint, whole on its line; the layers' and spheres' rows are named for
// their row and column, and stay so as rows come and go; the accuracy badge says in words how
// well the grid samples the waves, as the Plan tab does (accuracy.js); the Courant fraction's
// default is said whole; a source's mechanism is chosen, sized and set up through the form,
// and the receivers' lines and points and the snapshots edited, added and removed, and the
// layers' and spheres' quality factors and the attenuation set; and under a finger the
// Settings and FWI tabs' targets are 44 px at least (WCAG 2.5.5).

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";

const { chromium, devices } = lib.playwright();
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

const withPage = (name, options, check) => lib.withPage(browser, server.url, `form-${name}`, options, check);

/// The chosen source's wavelet frequency.
const FREQUENCY = '[data-source="wavelet.frequency"]';

/// A phone under a finger (pointer: coarse), at CSS pixels.
const phone = (width = 412) => ({ viewport: { width, height: 915 }, context: { ...devices["Pixel 7"], viewport: { width, height: 915 }, deviceScaleFactor: 1 } });

/// The roles a visitor acts on, which need a name.
const NAMED = /^(\s*)- (button|textbox|checkbox|combobox|spinbutton|radio|switch|link|listbox|searchbox)(?=$|:| \[)/;

/// The lines of `selector`'s accessibility snapshot for controls that have no name.
const unnamed = async (page, selector) =>
  (await page.locator(selector).ariaSnapshot())
    .split("\n")
    .filter((line) => NAMED.test(line))
    .map((line) => line.trim());

/// What the browser tells a screen reader `selector` is called and described as (Chromium's
/// own accessible name and description, through the DevTools protocol).
async function told(page, selector) {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
    const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector });
    assert.ok(nodeId, `no ${selector}`);
    const { nodes } = await cdp.send("Accessibility.getPartialAXTree", { nodeId, fetchRelatives: false });
    return { name: nodes[0].name?.value ?? "", description: nodes[0].description?.value ?? "" };
  } finally {
    await cdp.detach();
  }
}

/// Opens every folded part of the FWI tab (its <details>), as a click on each summary would.
const openFolded = (page) => page.$$eval("#fwi details:not([open]) > summary", (ss) => ss.forEach((s) => s.click()));

/// Each row's inputs' and remove button's names, and its cells' names as a card shows them.
const rowNames = (page, table) =>
  page.$$eval(`${table} tbody tr`, (rows) =>
    rows.map((tr) => ({
      inputs: [...tr.querySelectorAll("input")].map((i) => i.getAttribute("aria-label")),
      remove: tr.querySelector("button").getAttribute("aria-label"),
      shown: [...tr.querySelectorAll("td")].map((td) => getComputedStyle(td, "::before").content.replace(/^"|"$/g, "")),
      values: [...tr.querySelectorAll("input")].map((i) => i.value),
    })),
  );

const LAYER = ["top (m)", "vp (m/s)", "vs (m/s)", "ρ (kg/m³)", "qp", "qs"];
const SPHERE = ["centre x (m)", "centre y (m)", "centre z (m)", "radius (m)", "vp (m/s)", "vs (m/s)", "ρ (kg/m³)", "qp", "qs"];
const LINE = ["from x (m)", "from y (m)", "from z (m)", "to x (m)", "to y (m)", "to z (m)", "count"];
const POINT = ["x (m)", "y (m)", "z (m)"];

/// The names `what`'s rows should have, `n` of them.
const expected = (what, columns, n) =>
  Array.from({ length: n }, (_, r) => ({
    inputs: columns.map((c) => `${what} ${r + 1}, ${c}`),
    remove: `Remove ${what.toLowerCase()} ${r + 1}`,
  }));

test("every control of the Settings and FWI tabs has a name; the tables' rows keep theirs right", SLOW, () =>
  withPage("named", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    // Two more layers and a sphere, so that the tables have rows to name.
    await page.click("#layer-add");
    await lib.waitUntil(page, "a second layer", () => document.querySelectorAll("#layers tbody tr").length === 2);
    await page.click("#layer-add");
    await lib.waitUntil(page, "a third layer", () => document.querySelectorAll("#layers tbody tr").length === 3);
    await page.click("#sphere-add");
    await lib.waitUntil(page, "a sphere", () => document.querySelectorAll("#spheres tbody tr").length === 1);
    // And a point beside the example's two lines.
    await page.click("#point-add");
    await lib.waitUntil(page, "a point", () => document.querySelectorAll("#receiver-points tbody tr").length === 1);
    assert.deepEqual(await unnamed(page, "#panel-settings"), [], "on the Settings tab");
    // Each table and group is called by the name shown above it: no id is given twice, so
    // that what names one by its id names that one (the points' table was once "Nodes", the
    // grid's group's name).
    const ids = await page.$$eval("[id]", (es) => es.map((e) => e.id));
    assert.deepEqual(ids.filter((id, i) => ids.indexOf(id) !== i), [], "ids given twice");
    for (const [role, name, id] of [
      ["table", "Lines", "receiver-lines"],
      ["table", "Points", "receiver-points"],
      ["table", "Layers", "layers"],
      ["table", "Spheres", "spheres"],
      ["group", "Nodes", null],
    ]) {
      const named = page.getByRole(role, { name, exact: true });
      assert.equal(await named.count(), 1, `${role} "${name}"`);
      if (id) assert.equal(await named.getAttribute("id"), id);
    }
    const layers = await rowNames(page, "#layers");
    assert.deepEqual(
      layers.map(({ inputs, remove }) => ({ inputs, remove })),
      expected("Layer", LAYER, 3),
    );
    const spheres = await rowNames(page, "#spheres");
    assert.deepEqual(
      spheres.map(({ inputs, remove }) => ({ inputs, remove })),
      expected("Sphere", SPHERE, 1),
    );
    const lines = await rowNames(page, "#receiver-lines");
    assert.deepEqual(
      lines.map(({ inputs, remove }) => ({ inputs, remove })),
      expected("Line", LINE, 2),
    );
    const points = await rowNames(page, "#receiver-points");
    assert.deepEqual(
      points.map(({ inputs, remove }) => ({ inputs, remove })),
      expected("Point", POINT, 1),
    );
    // In the sidebar each row is a card, each number under a name that is in its input's
    // (WCAG 2.5.3, Label in Name), so a voice user can say what they see.
    for (const row of [...layers, ...spheres, ...lines, ...points]) {
      row.inputs.forEach((name, c) => assert.ok(row.shown[c] && name.includes(row.shown[c]), `"${row.shown[c]}" is not in "${name}"`));
    }
    // The snapshot names them so too.
    const snapshot = await page.locator("#layers").ariaSnapshot();
    assert.match(snapshot, /- spinbutton "Layer 3, ρ \(kg\/m³\)"/);
    assert.match(snapshot, /- button "Remove layer 2"/);
    // Removing the first layer renumbers the rows kept in place: the second layer's numbers
    // are now in the first row, and so is its name.
    const second = layers[1].values;
    await page.getByRole("button", { name: "Remove layer 1", exact: true }).click();
    await lib.waitUntil(page, "two layers", () => document.querySelectorAll("#layers tbody tr").length === 2);
    const kept = await rowNames(page, "#layers");
    assert.deepEqual(
      kept.map(({ inputs, remove }) => ({ inputs, remove })),
      expected("Layer", LAYER, 2),
    );
    assert.deepEqual(kept[0].values, second);
    assert.equal(await page.getByRole("spinbutton", { name: "Layer 1, vp (m/s)", exact: true }).inputValue(), second[1]);
    // The FWI tab's controls, with every folded part open.
    await page.click("#tab-fwi");
    await openFolded(page);
    assert.deepEqual(await unnamed(page, "#panel-fwi"), [], "on the FWI tab");
  }),
);

test("where the tables are rows, each column's header is in its inputs' names", SLOW, () =>
  withPage("rows-named", { query: "?example=sphere-inversion", viewport: { width: 760, height: 900 } }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    await page.click("#sphere-add");
    await page.click("#point-add");
    await lib.waitUntil(page, "a sphere and a point", () => document.querySelectorAll("#spheres tbody tr, #receiver-points tbody tr").length === 2);
    // Between about 560 and 860 px the model's fieldset is wider than 600 px, so its tables
    // are rows under their headers, not cards: a voice user says the header they see (WCAG
    // 2.5.3), and each word of it must be in the names of the inputs under it (the spheres'
    // "r" once named "radius (m)").
    const tables = await page.$$eval("table.rows", (tables) =>
      tables
        .filter((t) => t.checkVisibility() && t.tBodies[0].rows.length && getComputedStyle(t.tHead).position !== "absolute")
        .map((t) => ({
          id: t.id,
          headers: [...t.tHead.rows[0].cells].map((c) => c.textContent.trim()),
          names: [...t.tBodies[0].rows[0].querySelectorAll("input")].map((i) => i.getAttribute("aria-label")),
        })),
    );
    assert.deepEqual(tables.map((t) => t.id).sort(), ["layers", "receiver-lines", "receiver-points", "spheres"], "the tables shown as rows");
    const words = (s) => s.toLowerCase().split(/[\s,()]+/).filter(Boolean);
    const unsaid = tables.flatMap(({ id, headers, names }) =>
      names.flatMap((name, c) => (words(headers[c]).every((w) => words(name).includes(w)) ? [] : [`${id}: "${headers[c]}" not in "${name}"`])),
    );
    assert.deepEqual(unsaid, []);
  }),
);

test("a field's help opens and closes from the keyboard and describes its field", SLOW, () =>
  withPage("help", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    // Every field has one, each button named for its field, and every help closed at first.
    const buttons = await page.$$eval("#settings .help-button", (bs) =>
      bs.map((b) => ({ name: b.getAttribute("aria-label"), expanded: b.getAttribute("aria-expanded"), controls: b.getAttribute("aria-controls") })),
    );
    const fields = await page.$$eval("#settings [data-help]", (fs) => fs.length);
    assert.equal(buttons.length, fields);
    assert.ok(fields >= 18, `${fields} fields with help`);
    assert.equal(new Set(buttons.map((b) => b.name)).size, buttons.length, "two help buttons share a name");
    for (const b of buttons) {
      assert.match(b.name, /^About \S/);
      assert.equal(b.expanded, "false");
      assert.ok(await page.isHidden(`#${b.controls}`), `${b.name}'s help shows at first`);
    }
    // Each tab's first lines point a screen reader at the buttons named "About …", where the
    // eye sees the ⓘ, which is hidden from it: "Each button says …" was untrue of Add.
    for (const tab of ["fwi", "settings"]) {
      await page.click(`#tab-${tab}`);
      const hint = page.locator(`#panel-${tab} p.hint:has(.help-mark)`);
      assert.match(await hint.ariaSnapshot(), /Each About button says what its field does\./, tab);
    }
    // From the time step's choice, Tab reaches the Courant fraction's ⓘ, then the field.
    const help = "#courant-field .help-button";
    const line = `#${await page.getAttribute(help, "aria-controls")}`;
    await page.focus('input[name="dt-mode"]:checked');
    await page.keyboard.press("Tab");
    assert.ok(await page.$eval(help, (b) => b === document.activeElement), "Tab skips the ⓘ");
    assert.equal((await told(page, help)).name, "About Fraction of the stable step");
    // Enter opens it, Space closes it, as a button does.
    await page.keyboard.press("Enter");
    assert.equal(await page.getAttribute(help, "aria-expanded"), "true");
    assert.ok(await page.isVisible(line));
    const sentence = await page.textContent(line);
    assert.equal(sentence, await page.getAttribute("#courant-field", "data-help"));
    assert.match(sentence, /0\.85, or 0\.3 above order 4/);
    await page.keyboard.press("Space");
    assert.equal(await page.getAttribute(help, "aria-expanded"), "false");
    assert.ok(await page.isHidden(line));
    await page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
    assert.ok(await page.$eval("#courant", (i) => i === document.activeElement), "Tab from the ⓘ doesn't reach the field");
    // The field is described by its default, then its help, shown or not.
    const courant = await told(page, "#courant");
    assert.equal(courant.name, "Fraction of the stable step");
    assert.equal(courant.description, `Empty: 0.3, the default at order 8 with the time step's error kept. ${sentence}`);
    await page.click(help);
    assert.ok(await page.isHidden(line));
    assert.equal((await told(page, "#courant")).description, courant.description);
    // A check box, a group's fields and a table are described by theirs; a table's cells
    // aren't, which would say it at every one.
    const described = async (selector, field) =>
      assert.equal((await told(page, selector)).description, await page.getAttribute(field, "data-help"), selector);
    await described("#two-d", ".check:has(#two-d)");
    await described('[data-path="grid.spacing"][data-index="2"]', ".group:has(#spacing-name)");
    await described("#layers", "#layers-field");
    assert.equal(await page.getAttribute("#layers tbody input", "aria-describedby"), null);
    // Opened, it is still open after an edit fills the form again.
    const duration = ".line:has(#duration) .help-button";
    await page.click(duration);
    await page.fill("#duration", "0.5");
    await page.press("#duration", "Tab");
    await lib.waitUntil(page, "the edit", () => /^duration = 0\.5/m.test(document.querySelector("#editor").value));
    assert.equal(await page.getAttribute(duration, "aria-expanded"), "true");
    // With a configuration that doesn't read, the fields are disabled and the helps aren't:
    // what a field is for may be why.
    await page.fill("#editor", "[grid\n");
    await page.waitForSelector("#settings-error:not([hidden])");
    assert.ok(await page.isDisabled("#duration"));
    await page.click(help);
    assert.equal(await page.getAttribute(help, "aria-expanded"), "true");
  }),
);

test("a command-line flag in a help or a hint stays whole on its line", SLOW, async () => {
  // A browser breaks a line after a hyphen: "a run with --" over "remote", and "-" over "-cpu".
  for (const width of [320, 360, 412, 1280]) {
    await withPage(`flags-${width}`, { query: "?example=sphere-inversion", viewport: { width, height: 900 } }, async (page) => {
      await lib.waitReady(page);
      let found = 0;
      for (const tab of ["settings", "fwi"]) {
        await page.click(`#tab-${tab}`);
        await page.evaluate((tab) => {
          document.querySelectorAll(`#panel-${tab} details`).forEach((d) => (d.open = true));
          document.querySelectorAll(`#panel-${tab} .help-button[aria-expanded="false"]`).forEach((b) => b.click());
        }, tab);
        const { broken, flags } = await page.evaluate((tab) => {
          const broken = [];
          let flags = 0;
          for (const e of document.querySelectorAll(`#panel-${tab} :is(.help, .hint)`)) {
            if (!e.getClientRects().length) continue;
            const walker = document.createTreeWalker(e, NodeFilter.SHOW_TEXT);
            for (let node; (node = walker.nextNode()); ) {
              for (const m of node.data.matchAll(/--[a-z][a-z-]*/g)) {
                const range = document.createRange();
                range.setStart(node, m.index);
                range.setEnd(node, m.index + m[0].length);
                flags++;
                if (new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size > 1) broken.push(`${m[0]} in "${e.textContent.slice(0, 50)}…"`);
              }
            }
          }
          return { broken, flags };
        }, tab);
        assert.deepEqual(broken, [], `at ${width} px`);
        found += flags;
      }
      // The results' directory's --remote, the wavefields' --reconstruct, and the line under
      // them naming invert's --gpu, --cpu and --worker.
      assert.ok(found >= 5, `${found} flags at ${width} px`);
    });
  }
});

test("the FWI tab's fields are named in words, each with its help, and edit the inversion", SLOW, () =>
  withPage("fwi-help", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-fwi");
    // Every field has its help, closed at first, its button named for its field.
    const fields = await page.$$eval("#fwi [data-help]", (fs) => fs.map((f) => f.querySelector(".name").textContent.replace(/\s+/g, " ").trim()));
    const buttons = await page.$$eval("#fwi .help-button", (bs) => bs.map((b) => [b.getAttribute("aria-label"), b.getAttribute("aria-expanded")]));
    assert.deepEqual(
      buttons,
      fields.map((f) => [`About ${f}`, "false"]),
    );
    for (const name of ["Invert for", "Misfit", "Iterations", "Steps remembered", "First step's largest change", "Any step's largest change", "Weigh each component and shot alike", "Divide the gradient by the illumination", "Illumination floor", "Held fixed above (m)", "Bounds", "True model (TOML)"]) {
      assert.ok(fields.includes(name), `no field named "${name}" in ${fields.join(", ")}`);
    }
    // Each control is named so and described by its field's help, folded away or not.
    await openFolded(page);
    const described = async (selector, name) => {
      const field = await page.$eval(selector, (c) => c.closest("[data-help]").dataset.help);
      assert.deepEqual(await told(page, selector), { name, description: field }, selector);
    };
    await described("#fwi-misfit", "Misfit");
    await described("#fwi-iterations", "Iterations");
    await described("#fwi-pairs", "Steps remembered");
    await described("#fwi-first-step", "First step's largest change");
    await described("#fwi-precondition", "Divide the gradient by the illumination");
    await described("#fwi-fixed-above", "Held fixed above (m)");
    await described('[data-range="vs_range"][data-index="1"]', "vs to (m/s)");
    await described("#truth", "True model (TOML)");
    assert.match(await page.getAttribute("#fwi-fixed-above", "aria-describedby").then((id) => page.textContent(`#${id}`)), /sphere-inversion holds its top 60 m/);
    // Opened from the keyboard, it shows its sentence.
    await page.focus(".line:has(#fwi-pairs) .help-button");
    await page.keyboard.press("Enter");
    assert.equal(await page.getAttribute(".line:has(#fwi-pairs) .help-button", "aria-expanded"), "true");
    assert.match(await page.textContent(`#${await page.getAttribute("#fwi-pairs", "aria-describedby")}`), /^How many of its latest steps L-BFGS remembers/);
    // The fields edit [inversion]; the illumination's floor is the illumination's alone.
    const inversion = async () => /^\[inversion\]\n((?:.+\n)+)/m.exec(await page.inputValue("#editor"))[1];
    await edit(page, "#fwi-first-step", "0.05");
    assert.match(await inversion(), /^initial_step = 0\.05$/m);
    assert.ok(await page.isVisible("#fwi-water-level"));
    await page.uncheck("#fwi-precondition");
    await lib.waitUntil(page, "no illumination", () => /^precondition = false$/m.test(document.querySelector("#editor").value));
    await page.waitForSelector("#fwi-water-level-field", { state: "hidden" });
    await page.check("#fwi-precondition");
    await page.waitForSelector("#fwi-water-level-field:not([hidden])");
    await edit(page, "#fwi-fixed-above", "");
    assert.doesNotMatch(await inversion(), /fixed_above/);
    // The inversion's memory follows: held nowhere, the model has more unknowns than the
    // example's 7680.
    await lib.waitUntil(page, "more unknowns", () => Number(/of (\d+) unknowns/.exec(document.querySelector("#fwi-memory").textContent)?.[1]) > 7680);
  }),
);

test("the depth held fixed below, the wavefields, the receivers' runs and the step factors edit the inversion, which runs them", SLOW, () =>
  withPage("fwi-more", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-fwi");
    await openFolded(page);
    const described = async (selector, name, extra = []) => {
      const field = await page.$eval(selector, (c) => c.closest("[data-help]").dataset.help);
      assert.deepEqual(await told(page, selector), { name, description: [...extra, field].join(" ") }, selector);
    };
    await described("#fwi-fixed-below", "Held fixed below (m)");
    const byMachine = await page.textContent("#fwi-reconstruct-default");
    assert.match(byMachine, /^By machine: rebuilt where the inversion runs alone on a CPU, as this page's do/);
    await described("#fwi-reconstruct", "Forward wavefields", [byMachine]);
    await described("#fwi-receiver-runs", "Runs from the receivers");
    await described('[data-scale="rho"]', "ρ step factor");
    assert.deepEqual(await page.$$eval("#fwi-reconstruct option", (os) => os.map((o) => [o.value, o.textContent])), [
      ["", "By machine"],
      ["true", "Rebuilt"],
      ["false", "Replayed"],
    ]);
    const editor = () => page.inputValue("#editor");
    const memory = () => page.textContent("#fwi-memory");
    const unknowns = async () => Number(/of (\d+) unknowns/.exec(await memory())?.[1]);
    const settled = (what, predicate, arg) => lib.waitUntil(page, what, predicate, arg);
    await settled("the memory line", () => /of \d+ unknowns/.test(document.querySelector("#fwi-memory").textContent));
    assert.equal(await unknowns(), 7680);
    // Held fixed below 120 m too, above the absorbing layers at 170 m: half the unknowns;
    // emptied, as many as before.
    await edit(page, "#fwi-fixed-below", "120");
    assert.match(await editor(), /^fixed_above = 60\.0\nfixed_below = 120\.0$/m);
    await settled("half the unknowns", () => / of 3840 unknowns/.test(document.querySelector("#fwi-memory").textContent));
    await edit(page, "#fwi-fixed-below", "");
    assert.doesNotMatch(await editor(), /fixed_below/);
    await settled("the unknowns back", () => / of 7680 unknowns/.test(document.querySelector("#fwi-memory").textContent));
    // By machine, this page's inversion rebuilds the wavefields from the band, as Rebuilt
    // does; Replayed keeps checkpoints instead.
    const band = /the band around the layers/;
    assert.match(await memory(), band);
    const rebuilt = await memory();
    const pick = async (value, written) => {
      const before = await editor();
      await page.selectOption("#fwi-reconstruct", value);
      await settled(`reconstruct ${value}`, (b) => document.querySelector("#editor").value !== b, before);
      if (written) assert.match(await editor(), written);
      else assert.doesNotMatch(await editor(), /reconstruct/);
    };
    await pick("false", /^reconstruct = false$/m);
    await settled("checkpoints replayed", () => !/the band around the layers/.test(document.querySelector("#fwi-memory").textContent));
    await pick("true", /^reconstruct = true$/m);
    await settled("the band again", () => /the band around the layers/.test(document.querySelector("#fwi-memory").textContent));
    assert.equal(await memory(), rebuilt);
    await pick("", null);
    assert.equal(await page.inputValue("#fwi-reconstruct"), "");
    // The receivers' side: a part of the memory of its own, and the illumination's alone.
    assert.doesNotMatch(await memory(), /the receivers' side/);
    await edit(page, "#fwi-receiver-runs", "1");
    assert.match(await editor(), /^receiver_runs = 1$/m);
    await settled("the receivers' side", () => /the receivers' side of the illumination/.test(document.querySelector("#fwi-memory").textContent));
    await page.uncheck("#fwi-precondition");
    await page.waitForSelector("#fwi-receiver-runs-field", { state: "hidden" });
    await page.check("#fwi-precondition");
    await page.waitForSelector("#fwi-receiver-runs-field:not([hidden])");
    // A factor in a table of its own after [inversion]'s keys, before [output]; emptied with
    // the others 1, the table goes.
    await edit(page, '[data-scale="rho"]', "0.3");
    assert.match(await editor(), /^fixed_above = 60\.0\n(?:\w+ = \w+\n)+\n\[inversion\.scale\]\nrho = 0\.3\n\n\[output\]\n/m);
    assert.equal(await page.inputValue('[data-scale="vp"]'), "1");
    await edit(page, '[data-scale="rho"]', "");
    assert.doesNotMatch(await editor(), /inversion\.scale|rho = 0/);
    // The receivers' runs take part: an iteration runs with them.
    const invert = async () => {
      const mark = await lib.statusMark(page);
      await page.click("#fwi-run");
      await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 180_000 });
      return page.$$eval("#fwi-history tbody tr", (rs) => rs.map((r) => [...r.cells].map((c) => c.textContent)));
    };
    await edit(page, "#fwi-iterations", "1");
    const [, withReceivers] = await invert();
    await edit(page, "#fwi-receiver-runs", "0");
    // One iteration unscaled, then with vs's share of the steps a third of vp's: the same
    // start, another step.
    const [start, unscaled] = await invert();
    assert.deepEqual(start, ["0", "100%", "", "", ""]);
    assert.notDeepEqual(withReceivers, unscaled);
    await edit(page, '[data-scale="vs"]', "0.3");
    assert.match(await editor(), /^\[inversion\.scale\]\nvs = 0\.3\n/m);
    const [again, scaled] = await invert();
    assert.deepEqual(again, start);
    assert.equal(scaled[0], "1");
    assert.notEqual(scaled[1], unscaled[1], `the misfit after the scaled step, ${scaled[1]}, is the unscaled one's`);
  }),
);

test("the inversion's stages are cards: one put in first halves the corner, the inversion runs them, and taken out their iterations come back", SLOW, () =>
  withPage("fwi-stages", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-fwi");
    const editor = () => page.inputValue("#editor");
    const inversion = async () => (await editor()).slice((await editor()).indexOf("[inversion]"));
    const field = (role, name) => page.getByRole(role, { name, exact: true });
    assert.equal(await page.textContent("#fwi-stages-total"), "None: the iterations above, on the traces as recorded.");
    assert.equal(await field("button", "Add a lower stage").count(), 1);
    await edit(page, "#fwi-iterations", "1");
    // The first press makes two: below half the sources' 12 Hz, then the traces as recorded,
    // each with the iterations, which go from [inversion].
    let before = await editor();
    await page.click("#fwi-stage-add");
    await lib.waitUntil(page, "two stages", (b) => document.querySelector("#editor").value !== b, before);
    assert.match(await inversion(), /^fixed_above = 60\.0\n\n\[\[inversion\.stage\]\]\nmax_frequency = 6\.0\niterations = 1\n\n\[\[inversion\.stage\]\]\niterations = 1\n\n\[output\]/m);
    assert.doesNotMatch((await inversion()).split("[[inversion.stage]]")[0], /iterations/);
    await page.waitForSelector("#fwi-iterations-field", { state: "hidden" });
    assert.equal(await page.textContent("#fwi-stages-total"), "2 iterations over 2 stages");
    assert.equal(await field("spinbutton", "Stage 1, below (Hz)").inputValue(), "6");
    assert.equal(await field("spinbutton", "Stage 2, below (Hz)").inputValue(), "");
    assert.equal(await field("spinbutton", "Stage 2, iterations").inputValue(), "1");
    assert.equal(await field("combobox", "Stage 1, misfit").inputValue(), "");
    assert.equal(await field("button", "Remove stage 2").count(), 1);
    // The inversion runs them in turn, its iterations counted over both, each stage named.
    await page.evaluate(() => {
      window.__fwiStages = [];
      new MutationObserver(() => window.__fwiStages.push(document.querySelector("#fwi-stage").textContent)).observe(document.querySelector("#fwi-stage"), { childList: true, characterData: true, subtree: true });
    });
    const mark = await lib.statusMark(page);
    await page.click("#fwi-run");
    await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 180_000 });
    const said = await page.evaluate(() => window.__fwiStages);
    for (const line of [/^Computing iteration 1 of 2, stage 1 of 2 \(below 6 Hz, l2\)/, /^Computing the start of stage 2 of 2 \(l2\)/, /^Computing iteration 2 of 2, stage 2 of 2 \(l2\)/]) {
      assert.ok(said.some((s) => line.test(s)), `nothing said ${line} in ${JSON.stringify(said)}`);
    }
    assert.match(await page.textContent("#fwi-stage"), /^done: 2 iteration\(s\)/);
    assert.deepEqual(await page.$$eval("#fwi-history tbody tr", (rs) => rs.map((r) => r.cells[0].textContent)), ["0", "1", "2"]);
    // A stage's own misfit, and back to the one above; its corner emptied, the traces as
    // recorded.
    await page.selectOption('[aria-label="Stage 2, misfit"]', "traveltime");
    await lib.waitUntil(page, "the stage's misfit", () => /\[\[inversion\.stage\]\]\niterations = 1\nmisfit = "traveltime"\n/.test(document.querySelector("#editor").value));
    await page.selectOption('[aria-label="Stage 2, misfit"]', "");
    await lib.waitUntil(page, "the misfit above", () => !/misfit = "traveltime"/.test(document.querySelector("#editor").value));
    // A second press puts one first below half the first's corner, with its iterations.
    before = await editor();
    await page.click("#fwi-stage-add");
    await lib.waitUntil(page, "three stages", (b) => document.querySelector("#editor").value !== b, before);
    assert.match(await inversion(), /^\[\[inversion\.stage\]\]\nmax_frequency = 3\.0\niterations = 1\n\n\[\[inversion\.stage\]\]\nmax_frequency = 6\.0\n/m);
    assert.equal(await page.textContent("#fwi-stages-total"), "3 iterations over 3 stages");
    await edit(page, '[aria-label="Stage 2, below (Hz)"]', "");
    assert.equal((await inversion()).match(/max_frequency/g).length, 1);
    // A stage's mutes stay as the TOML has them, said on its card, and move with it.
    const muted = (await editor()).replace(/(\[\[inversion\.stage\]\]\niterations = 1\n)(?=\n\[output\])/, '$1[[inversion.stage.mute]]  # the slow waves\nkeep = "before"\nvelocity = 400.0\ntaper = 0.02\n');
    assert.notEqual(muted, await editor());
    await page.click("#tab-settings");
    await page.fill("#editor", muted);
    await page.click("#tab-fwi");
    await lib.waitUntil(page, "the mute's note", () => document.querySelector("#fwi-stages .stage:nth-child(3) .stage-mutes")?.textContent === "Its mute stays as the TOML has it.");
    assert.ok(await page.isHidden("#fwi-stages .stage:nth-child(1) .stage-mutes"));
    await page.click('[aria-label="Remove stage 1"]');
    await lib.waitUntil(page, "two stages again", () => document.querySelector("#fwi-stages-total").textContent === "2 iterations over 2 stages");
    assert.match(await inversion(), /^\[\[inversion\.stage\]\]\niterations = 1\n\[\[inversion\.stage\.mute\]\]  # the slow waves\nkeep = "before"\n/m);
    assert.equal(await page.textContent("#fwi-stages .stage:nth-child(2) .stage-mutes"), "Its mute stays as the TOML has it.");
    // Taken out, the last stage's iterations go back to [inversion], and its field with them.
    await page.click('[aria-label="Remove stage 2"]');
    await lib.waitUntil(page, "one stage", () => document.querySelector("#fwi-stages-total").textContent === "1 iteration over 1 stage");
    assert.doesNotMatch(await editor(), /inversion\.stage\.mute/);
    await page.click('[aria-label="Remove stage 1"]');
    await page.waitForSelector("#fwi-iterations-field:not([hidden])");
    assert.doesNotMatch(await editor(), /inversion\.stage/);
    assert.match(await inversion(), /^fixed_above = 60\.0\niterations = 1$/m);
    assert.equal(await page.inputValue("#fwi-iterations"), "1");
    assert.equal(await page.textContent("#fwi-stages-total"), "None: the iterations above, on the traces as recorded.");
  }),
);

/// The misfits as config.rs's MisfitKind names them, and as the FWI tab's selects say them.
const MISFITS = { l2: "L2 waveform", traveltime: "Time shifts", phase: "Phase", envelope: "Envelope", wasserstein: "Wasserstein", awi: "Matching filter" };

test("the misfits against cycle skipping are offered: an example's stages read back as written, each is written into [inversion] and a stage, and an inversion runs them", SLOW, () =>
  withPage("fwi-misfits", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    const sphere = await page.inputValue("#editor");
    const editor = () => page.inputValue("#editor");
    const shown = (selector) => page.$$eval(selector, (ss) => ss.map((s) => [s.value, s.selectedOptions[0]?.textContent ?? null]));
    const put = async (text, what, done) => {
      await page.click("#tab-settings");
      await page.fill("#editor", text);
      await page.click("#tab-fwi");
      await lib.waitUntil(page, what, done);
    };
    // The long-offset examples' stages, comments and all, in place of the sphere's iterations:
    // the first stage's misfit shows as the example writes it, the second's "As above".
    assert.equal(sphere.match(/^iterations = 5\n/gm)?.length, 1);
    for (const name of ["envelope", "wasserstein", "awi"]) {
      const example = await readFile(new URL(`../../examples/marmousi2/long-offset-1km-${name}.toml`, import.meta.url), "utf8");
      const stages = example.slice(example.indexOf("[[inversion.stage]]"));
      assert.match(stages, new RegExp(`^misfit = "${name}"$`, "m"));
      await put(sphere, "no stages", () => !document.querySelector("#fwi-stages .stage"));
      await put(sphere.replace(/^iterations = 5\n/m, "").replace("\n[output]", `\n${stages}\n[output]`), `${name}'s stages`, () => document.querySelectorAll("#fwi-stages .stage").length === 2);
      assert.deepEqual(await shown("#fwi-stages select"), [[name, MISFITS[name]], ["", "As above"]], name);
    }
    // And the inversion's own.
    await put(sphere.replace("[inversion]\n", '[inversion]\nmisfit = "wasserstein"\n'), "no stages", () => !document.querySelector("#fwi-stages .stage"));
    assert.deepEqual(await shown("#fwi-misfit"), [["wasserstein", "Wasserstein"]]);
    // Every one a run takes, in both selects.
    assert.deepEqual(await page.$eval("#fwi-misfit", (s) => [...s.options].map((o) => [o.value, o.textContent])), Object.entries(MISFITS));
    assert.deepEqual(await page.$eval("#fwi-stage-card", (t) => [...t.content.querySelectorAll("select option")].map((o) => [o.value, o.textContent])), [["", "As above"], ...Object.entries(MISFITS)]);
    // Each chosen is written into [inversion], then into a stage.
    await put(sphere, "L2", () => document.querySelector("#fwi-misfit").value === "l2");
    const inversion = async () => /^\[inversion\]\n((?:.+\n)+)/m.exec(await editor())[1];
    for (const name of ["envelope", "wasserstein", "awi"]) {
      await page.selectOption("#fwi-misfit", name);
      await lib.waitUntil(page, `[inversion]'s ${name}`, (n) => document.querySelector("#editor").value.includes(`misfit = "${n}"`), name);
      assert.equal((await inversion()).match(/^misfit = .*$/gm)?.join(), `misfit = "${name}"`);
    }
    await edit(page, "#fwi-iterations", "1");
    await page.click("#fwi-stage-add");
    await lib.waitUntil(page, "two stages", () => document.querySelectorAll("#fwi-stages .stage").length === 2);
    const first = async () => (await editor()).split("[[inversion.stage]]")[1];
    for (const name of ["awi", "wasserstein", "envelope"]) {
      await page.selectOption('[aria-label="Stage 1, misfit"]', name);
      await lib.waitUntil(page, `stage 1's ${name}`, (n) => document.querySelector("#editor").value.split("[[inversion.stage]]")[1].includes(`misfit = "${n}"`), name);
      assert.equal((await first()).match(/^misfit = .*$/gm)?.join(), `misfit = "${name}"`);
    }
    assert.match(await first(), /^\nmax_frequency = 6\.0\niterations = 1\nmisfit = "envelope"\n\n$/);
    // The browser's inversion runs them: the envelopes below 6 Hz, then the inversion's own
    // matching filters on the traces as recorded, each stage named with its misfit and each
    // iteration's misfit reported.
    await page.evaluate(() => {
      window.__fwiStages = [];
      new MutationObserver(() => window.__fwiStages.push(document.querySelector("#fwi-stage").textContent)).observe(document.querySelector("#fwi-stage"), { childList: true, characterData: true, subtree: true });
    });
    const mark = await lib.statusMark(page);
    await page.click("#fwi-run");
    await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 180_000 });
    const said = await page.evaluate(() => window.__fwiStages);
    for (const line of [/^Computing iteration 1 of 2, stage 1 of 2 \(below 6 Hz, envelope\)/, /^Computing the start of stage 2 of 2 \(awi\)/, /^Computing iteration 2 of 2, stage 2 of 2 \(awi\)/]) {
      assert.ok(said.some((s) => line.test(s)), `nothing said ${line} in ${JSON.stringify(said)}`);
    }
    assert.match(await page.textContent("#fwi-stage"), /^done: 2 iteration\(s\)/);
    const rows = await page.$$eval("#fwi-history tbody tr", (rs) => rs.map((r) => [r.cells[0].textContent, r.cells[1].textContent]));
    assert.deepEqual(rows.map((r) => r[0]), ["0", "1", "2"]);
    for (const [, misfit] of rows) assert.match(misfit, /^\d+(\.\d+)?%$/);
  }),
);

test("an edit the configuration refuses is said on the tab it was made on, and its field shows what is written again", SLOW, () =>
  withPage("refused", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    const editor = () => page.inputValue("#editor");
    // Typed and left: the reason on the tab in view, the field and the TOML as they were.
    const refused = async (selector, value, line) => {
      const before = await editor();
      const was = await page.inputValue(selector);
      await page.fill(selector, value);
      await page.press(selector, "Tab");
      assert.ok(await page.isVisible(line), `${line} isn't shown for ${selector} = ${value}`);
      assert.match(await page.textContent(line), new RegExp(`must be a whole number, not ${value.replace(".", "\\.")}$`));
      assert.equal(await page.inputValue(selector), was, `${selector} kept ${value}`);
      assert.equal(await editor(), before);
    };
    await page.click("#tab-fwi");
    await openFolded(page);
    await refused("#fwi-iterations", "2.5", "#fwi-error");
    await refused("#fwi-pairs", "-1", "#fwi-error");
    await refused("#fwi-receiver-runs", "1.5", "#fwi-error");
    // The next edit written, the reason goes.
    await edit(page, "#fwi-iterations", "3");
    assert.ok(await page.isHidden("#fwi-error"));
    // A stage's iterations too, its total as written.
    const before = await editor();
    await page.click("#fwi-stage-add");
    await lib.waitUntil(page, "two stages", (b) => document.querySelector("#editor").value !== b, before);
    await refused('[aria-label="Stage 1, iterations"]', "1.5", "#fwi-error");
    assert.equal(await page.textContent("#fwi-stages-total"), "6 iterations over 2 stages");
    // And on the Settings tab, under its heading.
    await page.click("#tab-settings");
    await refused("#pml-width", "2.5", "#settings-error");
    await refused('[aria-label="Nodes along x"]', "7.5", "#settings-error");
  }),
);

test("a form edit made while the form hasn't yet followed what was typed in the editor keeps what was typed", SLOW, () =>
  withPage("typed-then-form", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const typed = (await page.inputValue("#editor")).replace("position = [600.0, 0.0, 300.0]", "position = [600.0, 0.0, 450.0]");
    // The form follows the editor 300 ms after typing rests (app.js's edited): an edit within
    // them builds on the text as typed, not on the form's last reading of it.
    await page.fill("#editor", typed);
    const x = page.getByRole("spinbutton", { name: "Source position x (m)", exact: true });
    await x.fill("700");
    await x.press("Tab");
    assert.match(await page.inputValue("#editor"), /^position = \[700\.0, 0\.0, 450\.0\]$/m);
    // A table's row too, whose arrays are built from the entry it was filled with.
    const line = (await page.inputValue("#editor")).replace("from = [180.0, 0.0, 0.0]", "from = [180.0, 0.0, 30.0]");
    await page.fill("#editor", line);
    await edit(page, '[aria-label="Line 1, from x (m)"]', "200");
    assert.match(await page.inputValue("#editor"), /^from = \[200\.0, 0\.0, 30\.0\]$/m);
  }),
);

test("a row, card or stage removed from the keyboard leaves the focus on the remove button now in its place, else on Add", SLOW, () =>
  withPage("remove-focus", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const focused = () => page.evaluate(() => document.activeElement.getAttribute("aria-label") || document.activeElement.id || document.activeElement.tagName);
    // Pressed as a keyboard user does, the focus on the button first.
    const press = async (target) => {
      await (target.startsWith("#") ? page.locator(target) : page.getByRole("button", { name: target, exact: true })).focus();
      await page.keyboard.press("Enter");
    };
    const removes = async (name, focus) => {
      await press(name);
      assert.equal(await focused(), focus, `after ${name}`);
    };
    // The next one's, which takes the place of the one removed; with none after it, the one
    // before's; with none left, or the one left kept (the last layer, the last receivers),
    // Add's.
    await press("#point-add");
    await press("#point-add");
    await removes("Remove point 1", "Remove point 1");
    await removes("Remove point 1", "point-add");
    await removes("Remove line 2", "line-add");
    await press("#layer-add");
    await press("#layer-add");
    await removes("Remove layer 1", "Remove layer 1");
    await removes("Remove layer 2", "layer-add");
    await press("#sphere-add");
    await removes("Remove sphere 1", "sphere-add");
    await press("#snapshot-add");
    await removes("Remove snapshot 2", "Remove snapshot 1");
    await removes("Remove snapshot 1", "snapshot-add");
    await page.click("#tab-fwi");
    await press("#fwi-stage-add");
    await removes("Remove stage 1", "Remove stage 1");
    await removes("Remove stage 1", "fwi-stage-add");
  }),
);

test("an entry added from the keyboard leaves its Add button, which keeps the focus, in view", SLOW, () =>
  withPage("add-in-view", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    const seen = (add) =>
      page.evaluate((add) => {
        const button = document.querySelector(add);
        const r = button.getBoundingClientRect();
        const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        // Within a pixel: the page scrolls by whole pixels, its boxes sit at fractions.
        return { focused: document.activeElement === button, inView: r.top >= 0 && r.bottom <= innerHeight + 1, onTop: top === button };
      }, add);
    for (const [tab, add, entries] of [
      ["settings", "#line-add", "#receiver-lines tbody tr"],
      ["settings", "#point-add", "#receiver-points tbody tr"],
      ["settings", "#snapshot-add", "#snapshots > *"],
      ["settings", "#layer-add", "#layers tbody tr"],
      ["settings", "#sphere-add", "#spheres tbody tr"],
      ["fwi", "#fwi-stage-add", "#fwi-stages > *"],
    ]) {
      await page.click(`#tab-${tab}`);
      // At the foot of the window, where Tab leaves a button it reaches going down; an entry
      // put in above it, a card a few lines tall, pushed it and its ring out of sight.
      const count = await page.evaluate(
        ([add, entries]) => {
          const button = document.querySelector(add);
          button.scrollIntoView({ block: "end" });
          button.focus({ preventScroll: true });
          return document.querySelectorAll(entries).length;
        },
        [add, entries],
      );
      await page.keyboard.press("Space");
      await lib.waitUntil(page, `${add}'s entry`, ([entries, count]) => document.querySelectorAll(entries).length > count, [entries, count]);
      assert.deepEqual(await seen(add), { focused: true, inView: true, onTop: true }, add);
    }
  }),
);

test("the Courant fraction's default is said whole, and fits", SLOW, () =>
  withPage("courant", { query: "?example=explosion-2d", ...phone(320) }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    // What the empty field shows of its placeholder in CI's font, DejaVu Sans at the field's
    // size, against its width less its padding, border and spin buttons (15 px): all of it.
    const fits = async () => {
      const [placeholder, width, room] = await page.$eval("#courant", (input) => {
        const style = getComputedStyle(input);
        const context = document.createElement("canvas").getContext("2d");
        context.font = `${style.fontSize} "DejaVu Sans"`;
        const room = input.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - 15;
        return [input.placeholder, context.measureText(input.placeholder).width, room];
      });
      assert.ok(width <= room, `"${placeholder}" takes ${width.toFixed(1)} px of the ${room} shown`);
      return placeholder;
    };
    assert.equal(await fits(), "0.3");
    assert.equal(await page.textContent("#courant-default"), "Empty: 0.3, the default at order 8 with the time step's error kept.");
    // With the time step's error taken out, the default is 0.85.
    await page.check('[data-path="scheme.remove_time_dispersion"]');
    await lib.waitUntil(page, "the default to follow", () => document.querySelector("#courant").placeholder.startsWith("0.85"));
    assert.equal(await fits(), "0.85");
    assert.equal(await page.textContent("#courant-default"), "Empty: 0.85, the default with the time step's error taken out of the traces.");
    // And at order 4, whether or not the error is kept.
    await page.uncheck('[data-path="scheme.remove_time_dispersion"]');
    await page.selectOption("#order", "4");
    await lib.waitUntil(page, "order 4", () => /order 4/.test(document.querySelector("#courant-default").textContent));
    assert.equal(await page.textContent("#courant-default"), "Empty: 0.85, the default at order 4.");
  }),
);

/// Types `value` into the field `selector` and leaves it, as a person would, and waits for the
/// editor's text to change.
async function edit(page, selector, value) {
  const before = await page.inputValue("#editor");
  await page.fill(selector, value);
  await page.press(selector, "Tab");
  await lib.waitUntil(page, `${selector} written`, (b) => document.querySelector("#editor").value !== b, before);
}

/// The configuration's first source, as written.
const firstSource = async (page) => /^\[\[source\]\]\n((?:.+\n)+)/m.exec(await page.inputValue("#editor"))[1];

test("a source's mechanism is chosen and sized through the form, and set up so", SLOW, () =>
  withPage("mechanism", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const shown = () => page.$$eval("#settings [data-mechanism]", (fields) => fields.filter((f) => !f.hidden).map((f) => f.id));
    assert.equal(await page.inputValue("#mechanism"), "explosion");
    assert.equal(await page.inputValue("#explosion"), "1e10");
    assert.equal(await page.textContent('label[for="explosion"]'), "Peak moment rate (N·m/s per\u00a0m)");
    assert.ok(await page.isHidden("#source-mechanism"));
    // Each other mechanism takes the explosion's place, its size kept; the explosion's comment,
    // which describes it, goes with it, and the rest of the source stays.
    const wavelet = 'wavelet = { kind = "ricker", frequency = 12.0 }\n';
    await page.selectOption("#mechanism", "force");
    assert.equal(await firstSource(page), `position = [600.0, 0.0, 300.0]\nforce = [0.0, 0.0, 1e10]\n${wavelet}`);
    assert.deepEqual(await shown(), ["force-field"]);
    assert.equal(await page.textContent("#force-name"), "Peak force (N per\u00a0m)");
    assert.equal(await page.getAttribute('[data-source="force"][data-index="0"]', "aria-label"), "Force x (N per\u00a0m)");
    await edit(page, '[data-source="force"][data-index="0"]', "2e9");
    assert.match(await firstSource(page), /^force = \[2e9, 0\.0, 1e10\]$/m);
    // A fault, its size the force's largest component; then its strike and moment.
    await page.selectOption("#mechanism", "double_couple");
    assert.match(await firstSource(page), /^double_couple = \{ strike = 0\.0, dip = 90\.0, rake = 0\.0, m0 = 1e10 \}$/m);
    assert.deepEqual(await shown(), ["fault-field", "m0-field"]);
    await edit(page, '[data-source="double_couple.strike"]', "30");
    await edit(page, "#m0", "5e9");
    assert.match(await firstSource(page), /^double_couple = \{ strike = 30\.0, dip = 90\.0, rake = 0\.0, m0 = 5e9 \}$/m);
    // As a moment tensor it is the same fault (Aki and Richards), to seven figures.
    await page.selectOption("#mechanism", "moment");
    const tensor = "moment = { xx = -4.330127e9, yy = 4.330127e9, zz = 0.0, xy = 2.5e9, xz = 0.0, yz = 0.0 }";
    assert.equal(await firstSource(page), `position = [600.0, 0.0, 300.0]\n${tensor}\n${wavelet}`);
    assert.deepEqual(await shown(), ["moment-field"]);
    assert.equal(await page.inputValue('[data-source="moment.xx"]'), "-4.330127e9");
    await edit(page, '[data-source="moment.xz"]', "1e9");
    assert.match(await firstSource(page), /^moment = \{ .*xz = 1e9, yz = 0\.0 \}$/m);
    // A Gaussian's sizes are final moments, and the help says so in its name.
    await page.selectOption("#wavelet", "gaussian");
    await lib.waitUntil(page, "the Gaussian's unit", () => document.querySelector("#moment-name").textContent === "Moment tensor (N·m per\u00a0m)");
    assert.equal(await page.getAttribute("#moment-field .help-button", "aria-label"), "About Moment tensor (N·m per m)");
    assert.equal(await page.getAttribute('[data-source="moment.xy"]', "aria-label"), "Moment tensor xy (N·m per\u00a0m)");
    // Back to an explosion, the tensor's largest value its size; and set up so.
    await page.selectOption("#mechanism", "explosion");
    assert.match(await firstSource(page), /^explosion = 4\.330127e9$/m);
    assert.equal(await page.textContent('label[for="explosion"]'), "Final moment (N·m per\u00a0m)");
    const mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.ok(await page.isHidden("#changes"), "what is set up isn't the text");
  }),
);

test("a source with two mechanisms or none, which a run refuses, says so, and takes the one chosen", SLOW, () =>
  withPage("mechanism-not-one", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const toml = await page.inputValue("#editor");
    const explosion = /^explosion = .*$/m;
    const two = toml.replace(explosion, "explosion = 1e10\nforce = [0.0, 0.0, 1e9]");
    await page.fill("#editor", two);
    await page.waitForSelector("#source-mechanism:not([hidden])");
    assert.equal(await page.textContent("#source-mechanism"), "This source gives 2 mechanisms, and a run takes one: the one chosen below takes their place.");
    // Nothing is chosen, so the first given can be, its own size kept; each given shows its
    // fields.
    assert.equal(await page.$eval("#mechanism", (s) => s.selectedIndex), -1);
    assert.ok(await page.isVisible("#explosion-field"));
    assert.ok(await page.isVisible("#force-field"));
    await page.selectOption("#mechanism", "explosion");
    assert.match(await firstSource(page), /^position = .*\nexplosion = 1e10\nwavelet = /);
    assert.ok(await page.isHidden("#source-mechanism"));
    assert.ok(await page.isHidden("#force-field"));
    await page.fill("#editor", two);
    await page.waitForSelector("#source-mechanism:not([hidden])");
    await page.selectOption("#mechanism", "force");
    assert.match(await firstSource(page), /^position = .*\nforce = \[0\.0, 0\.0, 1e9\]\nwavelet = /);
    assert.ok(await page.isHidden("#source-mechanism"));
    await page.fill("#editor", toml.replace(/^explosion = .*\n/m, ""));
    await page.waitForSelector("#source-mechanism:not([hidden])");
    assert.equal(await page.textContent("#source-mechanism"), "This source gives no mechanism, and a run needs one: choose it below.");
    await page.selectOption("#mechanism", "double_couple");
    assert.match(await firstSource(page), /^position = .*\ndouble_couple = \{ strike = 0\.0, dip = 90\.0, rake = 0\.0, m0 = 1\.0 \}\nwavelet = /);
    const mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
  }),
);

test("the receivers' lines and points are edited, added and removed through the form, and set up so", SLOW, () =>
  withPage("receivers", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const field = (name) => page.getByRole("spinbutton", { name, exact: true });
    const text = () => page.inputValue("#editor");
    assert.equal(await field("Line 1, from x (m)").inputValue(), "180");
    assert.equal(await field("Line 1, count").inputValue(), "71");
    assert.equal(await page.textContent("#receiver-count"), "71 receivers in all.");
    assert.ok(await page.isHidden("#receiver-points"));
    // The last line or point stays.
    assert.ok(await page.getByRole("button", { name: "Remove line 1" }).isDisabled());
    // A line's count and end, its comment kept; a count that isn't one is refused.
    await edit(page, '#receiver-lines [aria-label="Line 1, count"]', "36");
    assert.match(await text(), /^count = 36  # one per node between the absorbing layers$/m);
    await edit(page, '#receiver-lines [aria-label="Line 1, to x (m)"]', "900");
    assert.match(await text(), /^to = \[900\.0, 0\.0, 0\.0\]$/m);
    const before = await text();
    for (const refused of ["0", "2.5"]) {
      await field("Line 1, count").fill(refused);
      await field("Line 1, count").press("Tab");
      assert.equal(await field("Line 1, count").inputValue(), "36");
      assert.equal(await text(), before, `count = ${refused} was written`);
    }
    // A point above the middle on the free surface, after the line, before the snapshot.
    await page.click("#point-add");
    await lib.waitUntil(page, "a point", () => /\[\[receivers\.point\]\]/.test(document.querySelector("#editor").value));
    assert.match(await text(), /count = 36 .*\n\n\[\[receivers\.point\]\]\nposition = \[600\.0, 0\.0, 0\.0\]\n\n# The whole x–z plane/);
    assert.equal(await page.textContent("#receiver-count"), "37 receivers in all.");
    await edit(page, '#receiver-points [aria-label="Point 1, z (m)"]', "120");
    assert.match(await text(), /^position = \[600\.0, 0\.0, 120\.0\]$/m);
    // A line along x on the surface, one per node between the side layers, as the example's
    // own was; the first removed, its comment with it.
    await page.click("#line-add");
    await lib.waitUntil(page, "a second line", () => document.querySelectorAll("#receiver-lines tbody tr").length === 2);
    assert.equal(await page.textContent("#receiver-count"), "108 receivers in all.");
    await page.getByRole("button", { name: "Remove line 1" }).click();
    await lib.waitUntil(page, "one line", () => document.querySelectorAll("#receiver-lines tbody tr").length === 1);
    const lines = [...(await text()).matchAll(/^\[\[receivers\.line\]\]\n(.*\n.*\n.*)$/gm)].map((m) => m[1]);
    assert.deepEqual(lines, ["from = [180.0, 0.0, 0.0]\nto = [1020.0, 0.0, 0.0]\ncount = 71"]);
    assert.equal(await field("Line 1, count").inputValue(), "71");
    assert.equal(await page.textContent("#receiver-count"), "72 receivers in all.");
    const mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.match(await page.textContent("#info"), /Receivers72 × /);
  }),
);

test("a line or point added to an inversion keeps clear of the absorbing layers, as the inversion examples' are", SLOW, () =>
  withPage("receivers-inversion", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    // A receiver within the stencil's reach of a side layer reads damped velocities, and the
    // inversion's gradient is then approximate (vibe-rations warns: "move them a node
    // further in"). So a line added here leaves order/2 = 4 nodes clear on each side, as the
    // example's own lines do: nodes 12 to 23 of 36, the layers 8 deep.
    await page.click("#line-add");
    await lib.waitUntil(page, "a third line", () => document.querySelectorAll("#receiver-lines tbody tr").length === 3);
    const lines = [...(await page.inputValue("#editor")).matchAll(/^\[\[receivers\.line\]\]\n(from.*\nto.*\ncount.*)$/gm)].map((m) => m[1]);
    assert.deepEqual(lines, [
      "from = [120.0, 120.0, 0.0]\nto = [230.0, 120.0, 0.0]\ncount = 12",
      "from = [120.0, 190.0, 0.0]\nto = [230.0, 190.0, 0.0]\ncount = 12",
      "from = [120.0, 155.0, 0.0]\nto = [230.0, 155.0, 0.0]\ncount = 12",
    ]);
    // Without a free surface the top is a layer too: the line goes as far under it.
    await page.uncheck('[data-path="boundary.free_surface"]');
    await lib.waitUntil(page, "no free surface", () => /free_surface = false/.test(document.querySelector("#editor").value));
    await page.click("#line-add");
    await lib.waitUntil(page, "a fourth line", () => document.querySelectorAll("#receiver-lines tbody tr").length === 4);
    await page.click("#point-add");
    await lib.waitUntil(page, "a point", () => /\[\[receivers\.point\]\]/.test(document.querySelector("#editor").value));
    const text = await page.inputValue("#editor");
    assert.match(text, /^from = \[120\.0, 155\.0, 120\.0\]\nto = \[230\.0, 155\.0, 120\.0\]\ncount = 12$/m);
    assert.match(text, /^position = \[175\.0, 155\.0, 120\.0\]$/m);
  }),
);

test("the snapshots are edited, added and removed through the form, and set up so", SLOW, () =>
  withPage("snapshots", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const control = (role, name) => page.getByRole(role, { name, exact: true });
    const snapshots = async () => [...(await page.inputValue("#editor")).matchAll(/^\[\[snapshot\]\]\n((?:\w.*\n)+)/gm)].map((m) => m[1]);
    const comment = "# The whole x–z plane every 50 ms. Red is down (positive z).";
    assert.equal(await control("combobox", "Snapshot 1, field").inputValue(), "vz");
    assert.equal(await control("combobox", "Snapshot 1, plane").inputValue(), "xz");
    assert.equal(await control("spinbutton", "Snapshot 1, at y (m)").inputValue(), "0");
    assert.equal(await control("spinbutton", "Snapshot 1, interval (s)").inputValue(), "0.05");
    assert.ok(await control("checkbox", "Snapshot 1, PNG").isChecked());
    // Each field, the comment above the snapshot kept.
    await edit(page, '[aria-label="Snapshot 1, interval (s)"]', "0.1");
    await control("combobox", "Snapshot 1, field").selectOption("p");
    await lib.waitUntil(page, "the clip in Pa", () => document.querySelector('[aria-label="Snapshot 1, clip (Pa)"]'));
    await edit(page, '[aria-label="Snapshot 1, clip (Pa)"]', "2.5");
    await control("checkbox", "Snapshot 1, .npy").check();
    await lib.waitUntil(page, "two formats", () => /^formats = \["png", "npy"\]$/m.test(document.querySelector("#editor").value));
    await control("combobox", "Snapshot 1, plane").selectOption("yz");
    await edit(page, '[aria-label="Snapshot 1, at x (m)"]', "600");
    assert.deepEqual(await snapshots(), ['field = "p"\nplane = "yz"\nat = 600.0\ninterval = 0.1\nclip = 2.5\nformats = ["png", "npy"]\n']);
    assert.ok((await page.inputValue("#editor")).includes(`${comment}\n[[snapshot]]`));
    // An empty clip leaves the run its own; the last format, and an interval of 0, are refused.
    await edit(page, '[aria-label="Snapshot 1, clip (Pa)"]', "");
    await control("checkbox", "Snapshot 1, PNG").uncheck();
    await lib.waitUntil(page, "npy alone", () => /^formats = \["npy"\]$/m.test(document.querySelector("#editor").value));
    const before = await page.inputValue("#editor");
    await control("checkbox", "Snapshot 1, .npy").click();
    assert.ok(await control("checkbox", "Snapshot 1, .npy").isChecked());
    await control("spinbutton", "Snapshot 1, interval (s)").fill("0");
    await control("spinbutton", "Snapshot 1, interval (s)").press("Tab");
    assert.equal(await control("spinbutton", "Snapshot 1, interval (s)").inputValue(), "0.1");
    assert.equal(await page.inputValue("#editor"), before);
    assert.deepEqual(await snapshots(), ['field = "p"\nplane = "yz"\nat = 600.0\ninterval = 0.1\nformats = ["npy"]\n']);
    // A vz section through the source on the x–z plane, ten over the run, after the first and
    // before [output]; made a volume, it is written as .npy alone, and has no "at".
    await page.click("#snapshot-add");
    await lib.waitUntil(page, "a second snapshot", () => document.querySelectorAll("#snapshots .snapshot").length === 2);
    assert.match(await page.inputValue("#editor"), /formats = \["npy"\]\n\n\[\[snapshot\]\]\nfield = "vz"\nplane = "xz"\nat = 0\.0\ninterval = 0\.06\n\n\[output\]/);
    await control("combobox", "Snapshot 2, plane").selectOption("volume");
    await lib.waitUntil(page, "a volume", () => /plane = "volume"/.test(document.querySelector("#editor").value));
    assert.equal((await snapshots())[1], 'field = "vz"\nplane = "volume"\nat = 0.0\ninterval = 0.06\nformats = ["npy"]\n');
    assert.ok(await page.locator("#snapshots .snapshot").nth(1).locator(".snapshot-at").isHidden());
    assert.ok(await control("checkbox", "Snapshot 2, PNG").isDisabled());
    // The first removed, its comment with it: the volume is the first now, and named so.
    await control("button", "Remove snapshot 1").click();
    await lib.waitUntil(page, "one snapshot", () => document.querySelectorAll("#snapshots .snapshot").length === 1);
    assert.deepEqual(await snapshots(), ['field = "vz"\nplane = "volume"\nat = 0.0\ninterval = 0.06\nformats = ["npy"]\n']);
    assert.ok(!(await page.inputValue("#editor")).includes(comment));
    assert.equal(await control("combobox", "Snapshot 1, plane").inputValue(), "volume");
    const mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
  }),
);

test("the results' directory, the side layers' damping, the slope and the interfaces are edited through the form, and set up so", SLOW, () =>
  withPage("boundary", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const control = (role, name) => page.getByRole(role, { name, exact: true });
    const section = async (name) => new RegExp(`^\\[${name}\\]\\n((?:\\w.*\\n)+)`, "m").exec(await page.inputValue("#editor"))?.[1];
    const boundary = "pml_width = 15  # nodes of absorbing layer on the sides and bottom\nfree_surface = true\n";
    assert.equal(await section("boundary"), boundary);
    assert.equal(await control("spinbutton", "Side layers' damping").inputValue(), "0.2");
    assert.ok(!(await control("checkbox", "Continue the surface's fields with their slope").isChecked()));
    assert.equal(await control("combobox", "Interfaces").inputValue(), "band-limited");
    assert.equal(await control("textbox", "Results in").inputValue(), "out/explosion-2d");
    // Each written at the end of its section, the comment beside pml_width kept.
    await edit(page, "#pml-sponge", "0");
    await control("checkbox", "Continue the surface's fields with their slope").check();
    await lib.waitUntil(page, "the slope", () => /^surface_slope = true$/m.test(document.querySelector("#editor").value));
    assert.equal(await section("boundary"), `${boundary}pml_sponge = 0.0\nsurface_slope = true\n`);
    await control("combobox", "Interfaces").selectOption("nodes");
    await lib.waitUntil(page, "the interfaces", () => /^interfaces = "nodes"$/m.test(document.querySelector("#editor").value));
    assert.match(await page.inputValue("#editor"), /\n\[model\]\ninterfaces = "nodes"\n\n\[\[model\.layer\]\]/);
    await edit(page, "#output-dir", "out/elsewhere");
    assert.equal(await section("output"), 'dir = "out/elsewhere"\n');
    // Emptied, the directory is the default, out, and the field says so; without a free
    // surface the damping and the slope, which are its, step aside.
    await edit(page, "#output-dir", "");
    assert.equal(await section("output"), undefined);
    assert.equal(await control("textbox", "Results in").inputValue(), "out");
    await control("checkbox", "Free surface on top (z = 0)").uncheck();
    await lib.waitUntil(page, "no free surface", () => /^free_surface = false$/m.test(document.querySelector("#editor").value));
    assert.ok(await page.locator("#sponge-field").isHidden());
    assert.ok(await page.locator("#slope-field").isHidden());
    await control("checkbox", "Free surface on top (z = 0)").check();
    await lib.waitUntil(page, "the damping again", () => !document.querySelector("#sponge-field").hidden);
    assert.equal(await control("spinbutton", "Side layers' damping").inputValue(), "0");
    const mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
  }),
);

test("the quality factors and the attenuation are edited through the form, and set up so; the FWI tab inverts such a model, its quality factors held", SLOW, () =>
  withPage("attenuation", { query: "?example=explosion-2d", expectError: true }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const control = (role, name) => page.getByRole(role, { name, exact: true });
    const text = () => page.inputValue("#editor");
    const layer = async () => /^\[\[model\.layer\]\]\n((?:\w.*\n)+)/m.exec(await text())[1];
    const placeholder = (name) => page.getAttribute(`[aria-label="${name}"]`, "placeholder");
    // Nothing lost: the quality factors empty, infinite, and the attenuation's fields aside.
    assert.equal(await control("spinbutton", "Layer 1, qs").inputValue(), "");
    assert.deepEqual([await placeholder("Layer 1, qp"), await placeholder("Layer 1, qs")], ["∞", "∞"]);
    assert.ok(await page.locator("#attenuation-fields").isHidden());
    // A large quality factor reads as the TOML writes it, 1e9, as a source's size does, not
    // in ten digits; emptied, its key goes.
    await edit(page, '[aria-label="Layer 1, qp"]', "1e9");
    assert.match(await layer(), /^qp = 1e9$/m);
    assert.equal(await control("spinbutton", "Layer 1, qp").inputValue(), "1e9");
    await edit(page, '[aria-label="Layer 1, qp"]', "");
    assert.doesNotMatch(await layer(), /qp/);
    // A qs: the layer attenuates; an empty qp shows what it takes, 3/4 (vp/vs)² qs, 67.66,
    // cut to the whole number a qp may be, and the attenuation's fields what a band and a
    // reference frequency left out take.
    await edit(page, '[aria-label="Layer 1, qs"]', "30");
    assert.equal(await layer(), "top = 0.0\nvp = 3000.0\nvs = 1730.0\nrho = 2400.0\nqs = 30.0\n");
    assert.equal(await placeholder("Layer 1, qp"), "67");
    await page.waitForSelector("#attenuation-fields:not([hidden])");
    assert.equal(await control("combobox", "Relaxation mechanisms").inputValue(), "3");
    const defaults = ["Band of constant Q from (Hz)", "Band of constant Q to (Hz)", "Speeds given at (Hz)"];
    assert.deepEqual(await Promise.all(defaults.map((name) => control("spinbutton", name).getAttribute("placeholder"))), ["0.3", "30", "12"]);
    const said = "Empty: Q held over 0.3–30 Hz, the two decades up to the sources' highest frequency, and the speeds given at 12 Hz, their dominant frequency.";
    assert.equal(await page.textContent("#attenuation-default"), said);
    assert.ok((await told(page, "#reference-frequency")).description.startsWith(`${said} The frequency`));
    // A qp, and [attenuation] after [boundary], before the model; one end of the band alone
    // waits for the other.
    await edit(page, '[aria-label="Layer 1, qp"]', "60");
    await control("combobox", "Relaxation mechanisms").selectOption("4");
    await lib.waitUntil(page, "the mechanisms", () => /^mechanisms = 4$/m.test(document.querySelector("#editor").value));
    await control("spinbutton", "Band of constant Q from (Hz)").fill("0.5");
    await control("spinbutton", "Band of constant Q from (Hz)").press("Tab");
    assert.doesNotMatch(await text(), /^band =/m);
    await edit(page, '[aria-label="Band of constant Q to (Hz)"]', "50");
    await edit(page, "#reference-frequency", "10");
    assert.match(await text(), /\nfree_surface = true\n\n\[attenuation\]\nmechanisms = 4\nband = \[0\.5, 50\.0\]\nreference_frequency = 10\.0\n\n\[\[model\.layer\]\]\n/);
    assert.equal(await layer(), "top = 0.0\nvp = 3000.0\nvs = 1730.0\nrho = 2400.0\nqs = 30.0\nqp = 60.0\n");
    // Emptied, the reference frequency is the default again.
    await edit(page, "#reference-frequency", "");
    assert.doesNotMatch(await text(), /reference_frequency/);
    assert.equal(await control("spinbutton", "Speeds given at (Hz)").getAttribute("placeholder"), "12");
    // A sphere takes the rock's quality factors.
    await page.click("#sphere-add");
    await lib.waitUntil(page, "a sphere", () => document.querySelectorAll("#spheres tbody tr").length === 1);
    assert.match(await text(), /\[\[model\.sphere\]\]\n(?:\w.*\n)*rho = 2400\.0\nqp = 60\.0\nqs = 30\.0\n/);
    assert.equal(await control("spinbutton", "Sphere 1, qp").inputValue(), "60");
    // Set up so; and the FWI tab inverts it, its quality factors held, as `invert` does. The
    // true model, put back from the start, loses as the start does, its sphere as the rock
    // there: the inversion changes vp, vs and ρ alone.
    let mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    await page.click("#truth-reset");
    assert.match(await page.inputValue("#truth"), /^qs = 30\.0\nqp = 60\.0\n\n\[\[model\.sphere\]\]\n(?:\w.*\n)*rho = 2400\.0\nqp = 60\.0\nqs = 30\.0\n\n\[\[model\.sphere\]\]\n(?:\w.*\n)*qp = 60\.0\nqs = 30\.0\n$/m);
    await page.waitForSelector("#fwi-memory:not([hidden])");
    assert.ok(await page.isHidden("#fwi-instead"));
    // By machine, its gradients replay checkpoints, though the page's inversions run alone on
    // a CPU: the line under the select says so, and the memory line counts them.
    const replayed = "By machine: replayed from checkpoints, since the model attenuates (qp, qs) and a step that loses can't be taken back; Rebuilt is refused.";
    assert.equal(await page.textContent("#fwi-reconstruct-default"), replayed);
    await lib.waitUntil(page, "the checkpoints", () => /checkpoints: \d+, every \d+ steps/.test(document.querySelector("#fwi-memory").textContent));
    assert.doesNotMatch(await page.textContent("#fwi-memory"), /the band around the layers/);
    const history = () => page.$$eval("#fwi-history tbody tr", (rs) => rs.map((r) => [...r.cells].map((c) => c.textContent)));
    mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inversion done", { since: mark });
    assert.match(await page.textContent("#fwi-stage"), /^done: the gradient at the start; [\d,]+ unknowns$/);
    await edit(page, "#fwi-iterations", "1");
    mark = await lib.statusMark(page);
    await page.click("#fwi-run");
    await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 180_000 });
    // The misfit falls, though the first step changes the model by 2% at most (65.7%).
    const [start, first] = await history();
    assert.deepEqual(start, ["0", "100%", "", "", ""]);
    assert.ok(parseFloat(first[1]) < 100, `the misfit after one iteration: ${JSON.stringify(await history())}`);
    assert.deepEqual(await lib.shownErrors(page), []);
    // Its gradients replay checkpoints: the forward wavefields rebuilt backwards are refused,
    // in the memory line and when the inversion starts.
    await openFolded(page);
    assert.ok((await told(page, "#fwi-reconstruct")).description.startsWith(`${replayed} `));
    let before = await page.inputValue("#editor");
    await page.selectOption("#fwi-reconstruct", "true");
    await lib.waitUntil(page, "reconstruct = true", (b) => document.querySelector("#editor").value !== b, before);
    const refusal = "the model attenuates (qp, qs), and a step in such a medium can't be taken back: its gradients replay checkpoints (leave out --reconstruct, --surface and reconstruct = true)";
    await lib.waitUntil(page, "the refusal", (r) => document.querySelector("#fwi-memory .why").textContent === r, refusal);
    mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Stopped", { since: mark, error: true });
    assert.deepEqual(await lib.shownErrors(page), [`The inversion stopped: ${refusal}`]);
    before = await page.inputValue("#editor");
    await page.selectOption("#fwi-reconstruct", "");
    await lib.waitUntil(page, "reconstruct left out", (b) => document.querySelector("#editor").value !== b, before);
    // Emptied, nothing is lost: the attenuation's fields step aside, what [attenuation] holds
    // kept, and the run sets up.
    await page.click("#tab-settings");
    for (const name of ["Layer 1, qp", "Layer 1, qs", "Sphere 1, qp", "Sphere 1, qs"]) await edit(page, `[aria-label="${name}"]`, "");
    assert.doesNotMatch(await text(), /^q[ps] =/m);
    await page.waitForSelector("#attenuation-fields", { state: "hidden" });
    assert.match(await page.textContent("#fwi-reconstruct-default"), /^By machine: rebuilt where the inversion runs alone on a CPU/);
    assert.match(await text(), /^mechanisms = 4\nband = \[0\.5, 50\.0\]$/m);
    mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
  }),
);

test("where the model attenuates the FWI tab inverts for its quality factors, pictured as 1/Q, and offers them nowhere else", SLOW, () =>
  withPage("fwi-quality", { query: "?example=explosion-2d" }, async (page) => {
    await lib.waitReady(page);
    const editor = () => page.inputValue("#editor");
    const box = (p) => `#fwi-parameters input[value="${p}"]`;
    const shown = (selector) => page.$eval(selector, (e) => !e.closest("[hidden]"));
    const tick = async (p, on) => {
      const before = await editor();
      await (on ? page.check(box(p)) : page.uncheck(box(p)));
      await lib.waitUntil(page, `${p} ticked ${on ? "on" : "off"}`, (b) => document.querySelector("#editor").value !== b, before);
    };
    // Nothing lost: no quality factor to invert for, nor its step factor.
    await page.click("#tab-fwi");
    await openFolded(page);
    for (const selector of [box("qp"), box("qs"), '[data-scale="qp"]', '[data-scale="qs"]']) assert.equal(await shown(selector), false, selector);
    // The rock loses: both are offered, unticked, beside the speeds the inversion takes by
    // default, and each step factor named.
    await page.click("#tab-settings");
    await edit(page, '[aria-label="Layer 1, qs"]', "30");
    await edit(page, '[aria-label="Layer 1, qp"]', "60");
    let mark = await lib.statusMark(page);
    await page.click("#apply");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    await page.click("#tab-fwi");
    await page.click("#truth-reset");
    for (const selector of [box("qp"), box("qs"), '[data-scale="qp"]', '[data-scale="qs"]']) assert.equal(await shown(selector), true, selector);
    assert.deepEqual(await page.$$eval("#fwi-parameters input", (bs) => bs.map((b) => [b.value, b.checked])), [
      ["vp", true],
      ["vs", true],
      ["rho", false],
      ["qp", false],
      ["qs", false],
    ]);
    assert.equal((await told(page, '[data-scale="qs"]')).name, "qs step factor");
    // A tick keeps the others, and the speeds ticked off leave qs alone: written as ticked.
    await tick("qs", true);
    assert.match(await editor(), /^parameters = \["vp", "vs", "qs"\]$/m);
    await tick("vp", false);
    await tick("vs", false);
    assert.match(await editor(), /^parameters = \["qs"\]$/m);
    // The true disc loses twice as much in shear as the rock; its gradient is pictured as
    // 1/Qs, the panel's only parameter inverted for.
    const truth = await page.inputValue("#truth");
    assert.match(truth, /\[\[model\.sphere\]\]\n(?:\w.*\n)*qp = 60\.0\nqs = 30\.0\n$/);
    await page.fill("#truth", truth.replace(/qp = 60\.0\nqs = 30\.0\n$/, "qp = 30.0\nqs = 15.0\n"));
    await lib.waitUntil(page, "the memory line", () => /of [\d,]+ unknowns/.test(document.querySelector("#fwi-memory").textContent));
    mark = await lib.statusMark(page);
    await page.click("#fwi-gradient");
    await lib.waitStatus(page, "Inversion done", { since: mark });
    assert.match(await page.textContent("#fwi-stage"), /^done: the gradient at the start; [\d,]+ unknowns$/);
    const radio = (p) => `#inversion-panel input[name="fwi-parameter"][value="${p}"]`;
    assert.equal(await shown(radio("qs")), true);
    assert.equal(await page.isChecked(radio("qs")), true);
    const words = { descent: "−gradient", "true-update": "the true update", model: "the model" };
    const picture = async (show) => {
      await page.selectOption("#fwi-show", show);
      await lib.waitUntil(
        page,
        `the ${show}`,
        (w) => document.querySelector("#inversion-title").textContent.includes(w) && !document.querySelector("#fwi-legend").hidden,
        words[show],
      );
      return {
        title: await page.textContent("#inversion-title"),
        caption: await page.textContent("#fwi-legend-caption"),
        ticks: await page.$$eval("#fwi-legend-ticks span", (ts) => ts.map((t) => t.textContent)),
      };
    };
    const descent = await picture("descent");
    assert.equal(descent.title, "1/Qs: −gradient, the way the misfit falls fastest, on the x–z plane, in 2D");
    assert.equal(descent.caption, "1/Qs: red where lossier would fit the data better, blue less lossy");
    const truer = await picture("true-update");
    assert.equal(truer.caption, "1/Qs: red lossier than the start, blue less lossy");
    // 1/Q has no unit, and no space is left for one.
    assert.ok(truer.ticks.length && truer.ticks.every((t) => t === t.trim()), JSON.stringify(truer.ticks));
    const model = await picture("model");
    assert.equal(model.caption, "1/Qs, the reciprocal of the quality factor");
    assert.deepEqual([model.ticks[0], model.ticks[2]], ["0.0333", "0.0667"]);
    assert.deepEqual(await lib.shownErrors(page), []);
    // Downloaded as Q, as model files take it.
    const [download] = await Promise.all([page.waitForEvent("download"), page.click("#fwi-download")]);
    assert.match(download.suggestedFilename(), /-qs\.npy$/);
    // A factor on its share of the steps, and an iteration with it: the misfit falls.
    await edit(page, '[data-scale="qs"]', "0.5");
    assert.match(await editor(), /^\[inversion\.scale\]\nqs = 0\.5$/m);
    await edit(page, "#fwi-iterations", "1");
    mark = await lib.statusMark(page);
    await page.click("#fwi-run");
    await lib.waitStatus(page, "Inversion done", { since: mark, timeout: 180_000 });
    const history = await page.$$eval("#fwi-history tbody tr", (rs) => rs.map((r) => [...r.cells].map((c) => c.textContent)));
    assert.equal(history.length, 2, JSON.stringify(history));
    assert.ok(parseFloat(history[1][1]) < 100, `the misfit after one iteration: ${JSON.stringify(history)}`);
    assert.deepEqual(await lib.shownErrors(page), []);
    // Nothing lost again: what the TOML still holds stays offered, to be taken out, and the
    // rest goes.
    await page.click("#tab-settings");
    for (const name of ["Layer 1, qp", "Layer 1, qs"]) await edit(page, `[aria-label="${name}"]`, "");
    await page.click("#tab-fwi");
    assert.equal(await shown(box("qp")), false);
    assert.equal(await shown(box("qs")), true);
    assert.equal(await shown('[data-scale="qp"]'), false);
    assert.equal(await shown('[data-scale="qs"]'), true);
    await tick("vs", true);
    await tick("qs", false);
    assert.match(await editor(), /^parameters = \["vs"\]$/m);
    assert.equal(await shown(box("qs")), false);
    await edit(page, '[data-scale="qs"]', "");
    assert.doesNotMatch(await editor(), /inversion\.scale/);
    assert.equal(await shown('[data-scale="qs"]'), false);
  }),
);

/// The ratio of two colours' contrast, as WCAG 2.2 defines it.
function contrast(a, b) {
  const luminance = (c) => {
    const [r, g, bl] = c.match(/[\d.]+/g).slice(0, 3).map((v) => {
      const s = Number(v) / 255;
      return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/// `selector`'s text colour and the first background behind it that isn't transparent.
const colours = (page, selector) =>
  page.$eval(selector, (e) => {
    let back = e;
    while (back && /rgba\(.*, 0\)|transparent/.test(getComputedStyle(back).backgroundColor)) back = back.parentElement;
    return [getComputedStyle(e).color, getComputedStyle(back ?? document.body).backgroundColor];
  });

for (const colorScheme of ["light", "dark"]) {
  // A placeholder says what an empty field runs at ("as recorded", "∞", the Courant
  // fraction's default), so it is text to read at 4.5:1 (WCAG 1.4.3), not the browser's
  // grey, 3.55:1 on the dark panel.
  test(`the placeholders of the Settings and FWI tabs are 4.5:1 at least (${colorScheme})`, SLOW, () =>
    withPage(`placeholders-${colorScheme}`, { query: "?example=sphere-inversion", context: { colorScheme } }, async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-fwi");
      await openFolded(page);
      await page.click("#fwi-stage-add");
      await page.waitForSelector('[aria-label="Stage 2, below (Hz)"]');
      const measured = [];
      for (const tab of ["#tab-fwi", "#tab-settings"]) {
        await page.click(tab);
        measured.push(
          ...(await page.$$eval(".tab-panel:not([hidden]) input[placeholder]:not([placeholder=''])", (inputs) =>
            inputs
              .filter((i) => i.offsetParent && !i.value)
              .map((i) => [i.getAttribute("aria-label") || i.id, i.placeholder, getComputedStyle(i, "::placeholder").color, getComputedStyle(i).backgroundColor]),
          )),
        );
      }
      assert.ok(measured.some(([, p]) => p === "as recorded") && measured.some(([, p]) => p === "∞"), JSON.stringify(measured));
      for (const [name, placeholder, color, background] of measured) {
        assert.ok(contrast(color, background) >= 4.5, `${name}'s "${placeholder}" is ${contrast(color, background).toFixed(2)}:1 (${color} on ${background})`);
      }
    }),
  );

  test(`the accuracy badge says in words how well the grid samples the waves (${colorScheme})`, SLOW, () =>
    withPage(`accuracy-${colorScheme}`, { query: "?example=explosion-2d", context: { colorScheme } }, async (page) => {
      await lib.waitReady(page);
      await page.click("#tab-settings");
      const badge = async () => ({
        word: await page.textContent("#settings-accuracy-level"),
        said: await page.textContent("#settings-accuracy-said"),
      });
      // A fine grid: the example's 12 m, 4.8 points per shortest wavelength.
      await page.waitForSelector("#settings-accuracy:not([hidden])");
      assert.deepEqual(await badge(), {
        word: "enough",
        said: "4.8 points per shortest wavelength (1730\u00a0m/s at 30\u00a0Hz), more than the 3.5 that order 8 with optimised coefficients needs.",
      });
      for (const selector of ["#settings-accuracy-level", "#settings-accuracy-said"]) {
        const [ink, back] = await colours(page, selector);
        assert.ok(contrast(ink, back) >= 4.5, `${selector} is ${ink} on ${back}: ${contrast(ink, back).toFixed(2)}`);
      }
      // The plan of the text before, shown while the new one's model files come, is dimmed,
      // but still read at 4.5:1: it is a status, not a control that is off (WCAG 1.4.3).
      await page.$eval("#settings-accuracy", (e) => (e.dataset.pending = "true"));
      for (const selector of ["#settings-accuracy .accuracy-name", "#settings-accuracy-level", "#settings-accuracy-said"]) {
        const [ink, back] = await page.$eval(selector, (e) => {
          // The ink at every opacity on its way up, over the panel behind it all (the badge's
          // own background is the panel's).
          let alpha = 1;
          for (let a = e; a; a = a.parentElement) alpha *= Number(getComputedStyle(a).opacity);
          let back = e;
          while (back && /rgba\(.*, 0\)|transparent/.test(getComputedStyle(back).backgroundColor)) back = back.parentElement;
          const rgb = (c) => c.match(/[\d.]+/g).slice(0, 3).map(Number);
          const [ink, under] = [rgb(getComputedStyle(e).color), rgb(getComputedStyle(back ?? document.body).backgroundColor)];
          return [`rgb(${ink.map((v, i) => alpha * v + (1 - alpha) * under[i]).join(", ")})`, `rgb(${under.join(", ")})`];
        });
        assert.ok(contrast(ink, back) >= 4.5, `${selector}, dimmed, is ${ink} on ${back}: ${contrast(ink, back).toFixed(2)}`);
      }
      await page.$eval("#settings-accuracy", (e) => delete e.dataset.pending);
      // A higher frequency, the same grid: too coarse, and what to do about it.
      const frequency = async (f, word) => {
        await page.fill(FREQUENCY, String(f));
        await page.press(FREQUENCY, "Tab");
        await lib.waitUntil(page, word, (w) => document.querySelector("#settings-accuracy-level").textContent === w, word);
      };
      await frequency(20, "too coarse");
      const coarse = await badge();
      assert.equal(
        coarse.said,
        "2.9 points per shortest wavelength (1730\u00a0m/s at 50\u00a0Hz), fewer than the 3.5 that order 8 with optimised coefficients needs: " +
          "the waves will be dispersed. A finer spacing, a lower frequency or a higher order samples them.",
      );
      assert.equal(await page.getAttribute("#settings-accuracy-level", "data-level"), "short");
      await frequency(16, "just enough");
      assert.match((await badge()).said, /^3\.6 points per shortest wavelength .*, within a tenth of the 3\.5/);
      // The Plan tab says the same.
      await page.click("#tab-plan");
      await page.waitForSelector("#plan-accuracy-level");
      assert.equal(await page.textContent("#plan-accuracy-level"), "just enough");
      assert.equal(await page.textContent("#plan-ppw"), "3.6");
    }),
  );
}

/// The targets a finger takes in `panel`, visible, as boxes: buttons, selects and fields, the
/// labels of check boxes and radio buttons (a tap on one is a tap on its box), summaries
/// and links. A label naming a field (`for`) isn't one: the field is.
/// The source mechanisms, the example's own (sphere-inversion's force) first.
const MECHANISMS = ["force", "explosion", "double_couple", "moment"];

/// Chooses the first source's mechanism, and waits for its fields.
async function showMechanism(page, mechanism) {
  await page.selectOption("#mechanism", mechanism);
  await lib.waitUntil(page, `the ${mechanism}'s fields`, (m) => !document.querySelector(`#settings [data-mechanism="${m}"]`).hidden, mechanism);
}

const targets = (page, panel) =>
  page.$$eval(
    `${panel} :is(button, select, input[type="number"], .check-line, .checks label, .segmented label, summary, a)`,
    (es) =>
      es
        .filter((e) => e.getClientRects().length && !e.closest("[hidden]"))
        .map((e) => {
          const r = e.getBoundingClientRect();
          const name = e.getAttribute("aria-label") ?? e.id ?? "";
          return { what: `${e.tagName.toLowerCase()} ${name || e.textContent.trim().slice(0, 30)}`, left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        }),
  );

test("under a finger the Settings and FWI tabs' targets are 44 px at least, and none overlap", SLOW, () =>
  withPage("targets", { query: "?example=sphere-inversion", ...phone(412) }, async (page) => {
    await lib.waitReady(page);
    assert.ok(await page.evaluate(() => matchMedia("(pointer: coarse)").matches), "the phone has no coarse pointer");
    await page.click("#tab-settings");
    await page.click("#layer-add");
    await page.click("#sphere-add");
    await lib.waitUntil(page, "a sphere", () => document.querySelectorAll("#spheres tbody tr").length === 1);
    // With a quality factor, for the attenuation's fields.
    await edit(page, '[aria-label="Layer 1, qs"]', "40");
    await page.waitForSelector("#attenuation-fields:not([hidden])");
    // With a help open, and the FWI tab's bounds.
    await page.$$eval(".line:has(#duration) .help-button", (bs) => bs.forEach((b) => b.click()));
    for (const [tab, panel] of [
      ["settings", "#panel-settings"],
      ["fwi", "#panel-fwi"],
    ]) {
      await page.click(`#tab-${tab}`);
      if (tab === "fwi") await openFolded(page);
      // On the Settings tab, with each source mechanism's fields.
      for (const mechanism of tab === "settings" ? MECHANISMS : [""]) {
        if (mechanism) await showMechanism(page, mechanism);
        const where = `the ${tab} tab${mechanism && ` with a ${mechanism}`}`;
        const boxes = await targets(page, panel);
        assert.ok(boxes.length > (tab === "fwi" ? 15 : 60), `${boxes.length} targets on ${where}`);
        const small = boxes.filter((b) => b.right - b.left < 44 - 0.01 || b.bottom - b.top < 44 - 0.01);
        assert.deepEqual(
          small.map((b) => `${b.what}: ${(b.right - b.left).toFixed(1)} × ${(b.bottom - b.top).toFixed(1)}`),
          [],
          `targets under 44 × 44 px on ${where}`,
        );
        const overlapping = [];
        for (let i = 0; i < boxes.length; i++) {
          for (let j = i + 1; j < boxes.length; j++) {
            const [a, b] = [boxes[i], boxes[j]];
            const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
            const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
            if (w > 0.5 && h > 0.5) overlapping.push(`${a.what} and ${b.what}`);
          }
        }
        assert.deepEqual(overlapping, [], `overlapping targets on ${where}`);
      }
    }
  }),
);

test("at 320 px under a finger the Settings and FWI tabs fit across", SLOW, () =>
  withPage("narrow", { query: "?example=sphere-inversion", ...phone(320) }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    await page.click("#layer-add");
    await page.click("#sphere-add");
    await lib.waitUntil(page, "a sphere", () => document.querySelectorAll("#spheres tbody tr").length === 1);
    await edit(page, '[aria-label="Layer 1, qs"]', "40");
    await page.waitForSelector("#attenuation-fields:not([hidden])");
    for (const tab of ["settings", "fwi"]) {
      await page.click(`#tab-${tab}`);
      if (tab === "fwi") await openFolded(page);
      // On the Settings tab, with each source mechanism's fields; every help open.
      for (const mechanism of tab === "settings" ? MECHANISMS : [""]) {
        if (mechanism) await showMechanism(page, mechanism);
        await page.$$eval(`#panel-${tab} .help-button`, (bs) => bs.forEach((b) => b.getClientRects().length && b.ariaExpanded === "false" && b.click()));
        const past = await page.evaluate((panel) => {
          const right = document.querySelector(panel).getBoundingClientRect().right;
          return [...document.querySelectorAll(`${panel} *`)]
            .filter((e) => e.getClientRects().length && !e.closest("thead, .unseen"))
            .filter((e) => e.getBoundingClientRect().right > right + 0.5)
            .map((e) => `${e.tagName.toLowerCase()}#${e.id}.${e.className}`);
        }, `#panel-${tab}`);
        assert.deepEqual(past, [], `past the ${tab} tab's edge${mechanism && ` with a ${mechanism}`}`);
        assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "the page scrolls sideways");
      }
    }
  }),
);

test("with a mouse the Settings and FWI tabs' targets are 24 px, or have room round them (WCAG 2.5.8)", SLOW, () =>
  withPage("targets-fine", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    assert.ok(await page.evaluate(() => matchMedia("(pointer: fine)").matches), "no mouse");
    await page.click("#tab-settings");
    for (const add of ["#point-add", "#sphere-add", "#snapshot-add"]) await page.click(add);
    await lib.waitUntil(page, "a sphere", () => document.querySelectorAll("#spheres tbody tr").length === 1);
    // 320 px is a 1280 px window at 400% (WCAG 1.4.10), where labels wrap and close up.
    for (const width of [320, 412, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      for (const tab of ["settings", "fwi"]) {
        await page.click(`#tab-${tab}`);
        if (tab === "fwi") await openFolded(page);
        // A target under 24 × 24 px passes if a 24 px circle on its centre meets no other
        // target and no other such circle: the FWI tab's folds were 20 px, one right over a
        // check box's label at 320 px.
        const close = await page.$$eval(`#panel-${tab} :is(button, input, select, summary, a[href])`, (es) => {
          const boxes = es
            .filter((e) => e.checkVisibility() && !e.closest("[hidden]"))
            .map((e) => {
              const box = e.matches("input[type=checkbox], input[type=radio]") && e.closest("label") ? e.closest("label") : e;
              const r = box.getBoundingClientRect();
              const what = e.getAttribute("aria-label") || e.labels?.[0]?.textContent.trim() || e.textContent.trim() || e.id;
              return { what: `${e.tagName.toLowerCase()} ${what.slice(0, 40)}`, r, small: r.width < 24 - 0.01 || r.height < 24 - 0.01, x: r.left + r.width / 2, y: r.top + r.height / 2 };
            });
          const out = [];
          for (const a of boxes.filter((b) => b.small)) {
            for (const b of boxes) {
              if (a === b) continue;
              const dx = Math.max(b.r.left - a.x, 0, a.x - b.r.right);
              const dy = Math.max(b.r.top - a.y, 0, a.y - b.r.bottom);
              const near = b.small ? Math.hypot(a.x - b.x, a.y - b.y) < 24 - 0.01 : Math.hypot(dx, dy) < 12 - 0.01;
              if (near) out.push(`${a.what} (${a.r.width.toFixed(1)} × ${a.r.height.toFixed(1)}) and ${b.what}`);
            }
          }
          return out;
        });
        assert.deepEqual(close, [], `on the ${tab} tab at ${width} px`);
      }
    }
  }),
);

test("with WCAG 1.4.12's text spacing every option of the Settings and FWI tabs' selects fits it shut", SLOW, () =>
  withPage("text-spacing", { query: "?example=sphere-inversion" }, async (page) => {
    await lib.waitReady(page);
    // The spacing a reader may set for themselves (WCAG 1.4.12, Text Spacing), in CI's font.
    await page.addStyleTag({
      content: `:root, :root[data-theme] { --font: "DejaVu Sans" !important; }
        * { line-height: 1.5 !important; letter-spacing: 0.12em !important; word-spacing: 0.16em !important; }
        p { margin-bottom: 2em !important; }`,
    });
    await page.click("#tab-settings");
    await page.click("#snapshot-add");
    await lib.waitUntil(page, "a snapshot", () => document.querySelectorAll("#snapshots .snapshot").length > 1);
    // Stages, whose cards' selects offer the misfits at 12 px.
    await page.click("#tab-fwi");
    await page.click("#fwi-stage-add");
    await lib.waitUntil(page, "two stages", () => document.querySelectorAll("#fwi-stages .stage").length === 2);
    for (const width of [320, 412, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      for (const tab of ["settings", "fwi"]) {
        await page.click(`#tab-${tab}`);
        if (tab === "fwi") await openFolded(page);
        // A closed select shows its width less 36 px (docs/notes/server.md, "The page's runs on
        // the server"); each option is measured as set, spacing and all, in a span beside it.
        const cut = await page.$$eval(`#panel-${tab} select`, (selects) =>
          selects
            .filter((s) => s.checkVisibility())
            .flatMap((s) => {
              const style = getComputedStyle(s);
              const span = document.createElement("span");
              Object.assign(span.style, {
                position: "absolute",
                whiteSpace: "pre",
                font: `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`,
                letterSpacing: style.letterSpacing,
                wordSpacing: style.wordSpacing,
              });
              document.body.append(span);
              const room = s.clientWidth - 36;
              const over = [...s.options].flatMap((o) => {
                span.textContent = o.textContent;
                const w = span.getBoundingClientRect().width;
                return w > room ? [`${s.id || s.getAttribute("aria-label")}: "${o.textContent}" ${w.toFixed(1)} of ${room}`] : [];
              });
              span.remove();
              return over;
            }),
        );
        assert.deepEqual(cut, [], `on the ${tab} tab at ${width} px`);
      }
    }
  }),
);
