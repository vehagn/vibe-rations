// The Settings form speaks plainly (M7): each field's ⓘ help (help.js) opens and closes from
// the keyboard and describes its field; the Courant fraction's default is said whole.

import assert from "node:assert/strict";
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

/// A phone under a finger (pointer: coarse), at CSS pixels.
const phone = (width = 412) => ({ viewport: { width, height: 915 }, context: { ...devices["Pixel 7"], viewport: { width, height: 915 }, deviceScaleFactor: 1 } });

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
