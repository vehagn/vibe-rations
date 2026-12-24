// The configuration's editor (M7): Copy link puts the configuration in the page's address
// (share.js: raw DEFLATE, base64url, after #config=) and copies it; opened in a new page,
// the link puts the same text in the editor and sets it up, under "Yours" as shared.toml,
// on a run server's page too, planned there, unless the page can't plan it: that one waits
// for Apply, which sets it up on the server to show it. A link that can't be read, a bomb among them, is refused in words, the example set up
// in its place; and a link pasted over the page's own address opens without a reload. A
// text that doesn't read says why and where under the editor, once typing rests, and Show
// selects the place.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { deflateRawSync } from "node:zlib";
import { after, before, test } from "node:test";
import * as lib from "./lib.mjs";
import { DIST } from "./serve.mjs";

const { chromium } = lib.playwright();
const SLOW = { timeout: 240_000 };

/// `vibe-rations serve`, for the test of a run server's page (as server.test.mjs runs it).
const BIN = process.env.VIBE_RATIONS_BIN ?? fileURLToPath(new URL("../../target/release/vibe-rations", import.meta.url));
const unbuilt = existsSync(BIN) ? false : `${BIN} isn't built: \`cargo build --release\` (or set VIBE_RATIONS_BIN)`;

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

/// A run server serving the page, its runs kept in a directory of their own: {url, api, stop}.
async function runServer() {
  const data = mkdtempSync(join(tmpdir(), "vibe-rations-runs-"));
  const child = spawn(BIN, ["serve", "--listen", "127.0.0.1:0", "--data", data, "--page", process.env.WEB_DIST ?? DIST], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  // It says where it listens on stderr: "serving on http://127.0.0.1:<port>: …".
  const url = await new Promise((resolve, reject) => {
    createInterface({ input: child.stderr }).on("line", (line) => {
      const found = line.match(/serving on (http:\/\/[^\s:]+:\d+)/);
      if (found) resolve(`${found[1]}/`);
    });
    child.on("exit", (code) => reject(new Error(`vibe-rations serve exited (${code}) before it listened`)));
    child.on("error", reject);
  });
  const api = async (path) => {
    const response = await fetch(new URL(path, url));
    return path.endsWith("/config") ? response.text() : response.json();
  };
  const stop = () => {
    child.kill();
    rmSync(data, { recursive: true, force: true });
  };
  return { url, api, stop };
}

const withPage = (name, options, check) => lib.withPage(browser, server.url, `editor-${name}`, options, check);

/// The page's first example, as served.
const FIRST = await readFile(new URL("../../examples/explosion-2d.toml", import.meta.url), "utf8");

/// Bytes as a link's payload, compressed by zlib, not the page: base64url, no padding.
const payload = (bytes) => deflateRawSync(bytes, { level: 9 }).toString("base64url");

/// The run's steps, "step / total"'s total.
const total = async (page) => (await lib.steps(page))[1];

test("Copy link puts the configuration in the address and the clipboard, and the link sets it up in a new page", SLOW, async () => {
  const clipboard = { context: { permissions: ["clipboard-read", "clipboard-write"] } };
  let link, text, steps;
  await withPage("copy", clipboard, async (page) => {
    await lib.waitReady(page);
    const before = await total(page);
    // An edit the run shows (a longer run: more steps), and words of more than one byte.
    text = (await page.inputValue("#editor"))
      .replace(/^duration = 0\.6\b/m, "duration = 0.75")
      .replace(/^# An explosion/, "# Shared – ρ in kg/m³ ✓ 😀\n# An explosion");
    assert.match(text, /^duration = 0\.75/m);
    const mark = await lib.statusMark(page);
    await lib.applyConfig(page, text);
    await lib.waitStatus(page, "Ready to run", { since: mark });
    steps = await total(page);
    assert.ok(steps > before, `${steps} steps, ${before} before`);
    await page.click("#share-link");
    await lib.waitUntil(page, "the link said", () => document.querySelector("#share-said").textContent !== "");
    const said = await page.textContent("#share-said");
    assert.match(said, /^Copied a link that opens this configuration as it is now\.$/);
    // A static host's page: nothing of a run server, nor of model files (it names none).
    link = await page.evaluate(() => navigator.clipboard.readText());
    assert.equal(link, page.url(), "the address and the clipboard hold the same link");
    const url = new URL(link);
    assert.match(url.hash, /^#config=[A-Za-z0-9_-]+$/);
    assert.equal(url.pathname, new URL(server.url).pathname);
    // Shorter than the text, base64url's third more included (1603 characters for 2213).
    assert.ok(url.hash.length < text.length, `${url.hash.length} characters for ${text.length}`);
    // An edit after copying: what was said of the link goes, as the link holds the text before.
    await page.fill("#editor", `${text}\n# more\n`);
    await lib.waitUntil(page, "the line cleared", () => document.querySelector("#share-said").textContent === "");
    assert.equal(page.url(), link, "the address keeps the link copied");
  });
  // Opened in another page: the same text, set up, under "Yours".
  await withPage("opened", { query: link }, async (page) => {
    await lib.waitReady(page);
    assert.equal(await page.inputValue("#editor"), text);
    assert.equal(await total(page), steps);
    assert.equal(await page.inputValue("#example"), "opened:shared.toml");
    assert.equal(await page.$eval("#example", (s) => s.selectedOptions[0].parentElement.label), "Yours");
    assert.equal(await page.inputValue("#command-file"), "shared.toml");
    assert.match(await page.textContent("#example-description"), /^Shared – ρ in kg\/m³ ✓ 😀 An explosion/);
    // A reload opens it again: the address still holds it.
    assert.equal(new URL(page.url()).hash, new URL(link).hash);
    // Another example chosen takes it out of the address.
    const mark = await lib.statusMark(page);
    await page.selectOption("#example", "layered-2d.toml");
    await lib.waitStatus(page, "Ready to run", { since: mark });
    assert.equal(new URL(page.url()).hash, "");
  });
});

test("a configuration that names model files says a link can't carry them", SLOW, () =>
  // The page asks for the files it names to plan them, and finds none.
  withPage("files", { context: { permissions: ["clipboard-read", "clipboard-write"] }, allow: /examples\/model\/(vp|vs|rho)\.npy/ }, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const named = FIRST.replace(/\[\[model\.layer\]\][^[]*/, '[model.files]\nvp = "model/vp.npy"\nvs = "model/vs.npy"\nrho = "model/rho.npy"\n\n');
    assert.match(named, /\[model\.files\]/);
    await page.fill("#editor", named);
    await page.click("#share-link");
    await lib.waitUntil(page, "the link said", () => document.querySelector("#share-said").textContent !== "");
    assert.match(
      await page.textContent("#share-said"),
      /^Copied a link .*\. A link can't carry the model files it names: whoever opens it opens model\/vp\.npy, model\/vs\.npy, model\/rho\.npy with Open files…\.$/,
    );
  }),
);

test("a link that can't be read is refused in words, the example set up in its place", SLOW, async () => {
  // 64 MiB of zeros in 65 KB of DEFLATE: refused at 1 MiB, long before it is unpacked.
  const bomb = payload(Buffer.alloc(64 << 20));
  await withPage("bomb", { query: `#config=${bomb}`, expectError: true }, async (page) => {
    await lib.waitStatus(page, "Ready to run", { error: true, timeout: lib.READY_TIMEOUT });
    assert.equal(await page.inputValue("#editor"), FIRST);
    assert.equal(await page.inputValue("#example"), "explosion-2d.toml");
    // Said under the example's set-up, which would have cleared it.
    assert.deepEqual(await lib.shownErrors(page), [
      "The link's configuration wasn't opened: its configuration unpacks to more than 1 MiB, more than a link may hold. The example in the list is set up instead",
    ]);
    assert.ok(await page.isVisible("#error"));
    assert.equal(new URL(page.url()).hash, "", "the address no longer holds it");
    // Pasted over the page's address, others are refused as they come, the page left as it is.
    const valid = payload(Buffer.from(FIRST));
    const refusals = [
      ["abc!def", /isn't base64url/],
      [payload(Buffer.from([0xff, 0xfe, 0x41])), /isn't UTF-8 text/],
      [Buffer.from("plainly not compressed").toString("base64url"), /doesn't decompress/],
      [valid.slice(0, -6), /doesn't decompress/],
      // Bytes after its last block: an error, as the standard has it.
      [Buffer.concat([deflateRawSync(Buffer.from(FIRST)), Buffer.from([1, 2, 3])]).toString("base64url"), /doesn't decompress/],
      ["", /holds no configuration/],
    ];
    for (const [hash, why] of refusals) {
      // The box hidden and its record emptied, so that the same words again count.
      await page.evaluate(() => {
        document.querySelector("#error").hidden = true;
        window.__errors.length = 0;
      });
      await page.evaluate((h) => (location.hash = `config=${h}`), hash);
      await lib.waitUntil(page, `the refusal of ${hash.slice(0, 20)}`, () => window.__errors.length > 0);
      const [shown] = await lib.shownErrors(page);
      assert.match(shown, /^The link's configuration wasn't opened: /);
      assert.match(shown, why);
      assert.equal(await page.inputValue("#editor"), FIRST);
      assert.equal(new URL(page.url()).hash, "");
    }
    // And one that reads is opened, as it would be with the page.
    const mark = await lib.statusMark(page);
    const other = FIRST.replace(/^duration = 0\.6\b/m, "duration = 0.5");
    await page.evaluate((h) => (location.hash = `config=${h}`), payload(Buffer.from(other)));
    await lib.waitStatus(page, "Ready to run", { since: mark, error: true });
    assert.equal(await page.inputValue("#editor"), other);
    assert.equal(await page.inputValue("#example"), "opened:shared.toml");
  });
});

test("a link pasted over the address while the page starts is opened, and stays in the address", SLOW, async () => {
  const text = FIRST.replace(/^duration = 0\.6\b/m, "duration = 0.4");
  const hash = `#config=${payload(Buffer.from(text))}`;
  // The solver's script held back, so that the page is still starting when the link comes.
  let release;
  const held = new Promise((resolve) => (release = resolve));
  const prepare = (page) =>
    page.route("**/worker.js", async (route) => {
      await held;
      await route.continue();
    });
  await withPage("link-while-starting", { prepare }, async (page) => {
    await page.evaluate((h) => (location.hash = h), hash);
    await lib.sleep(300);
    release();
    await lib.waitReady(page);
    assert.equal(await page.inputValue("#editor"), text);
    assert.equal(await page.inputValue("#example"), "opened:shared.toml");
    // So a reload opens it again.
    assert.equal(await page.evaluate(() => location.hash), hash);
  });
});

test("where the page may not write the clipboard, Copy link shows the link, selected", SLOW, async () => {
  // A host name over plain http is no secure context: no navigator.clipboard.
  const insecure = await chromium.launch({ args: ["--host-resolver-rules=MAP sharebox.test 127.0.0.1"] });
  try {
    // Not isolated there either: the browser says it ignores the page's COOP header.
    const allow = /Cross-Origin-Opener-Policy header has been ignored/;
    await lib.withPage(insecure, `http://sharebox.test:${new URL(server.url).port}/`, "editor-insecure", { allow }, async (page) => {
      await lib.waitReady(page);
      assert.equal(await page.evaluate(() => window.isSecureContext || "clipboard" in navigator), false);
      await page.click("#tab-settings");
      await page.click("#share-link");
      await lib.waitUntil(page, "the link said", () => document.querySelector("#share-said").textContent !== "");
      const shown = await page.$eval("#share-text", (t) => ({ hidden: t.hidden, value: t.value, focused: document.activeElement === t, selected: t.value.slice(t.selectionStart, t.selectionEnd) }));
      assert.equal(shown.hidden, false);
      assert.equal(shown.value, page.url());
      assert.match(shown.value, /#config=[A-Za-z0-9_-]+$/);
      assert.ok(shown.focused);
      assert.equal(shown.selected, shown.value);
      // execCommand may copy it, or leave it to the visitor.
      assert.match(await page.textContent("#share-said"), /^(Copied a link|The link below, selected,) /);
    });
  } finally {
    await insecure.close();
  }
});

test("on a run server's page, a link opens at once, planned on the page, and Run sets its run up there, as Copy link says", { ...SLOW, skip: unbuilt }, async () => {
  const served = await runServer();
  try {
    const clipboard = { context: { permissions: ["clipboard-read", "clipboard-write"] } };
    const text = FIRST.replace(/^duration = 0\.6\b/m, "duration = 0.45");
    let link, first;
    await lib.withPage(browser, served.url, "editor-server", clipboard, async (page) => {
      await lib.waitReady(page);
      first = await total(page);
      await page.click("#tab-settings");
      await page.fill("#editor", text);
      await page.click("#share-link");
      await lib.waitUntil(page, "the link said", () => document.querySelector("#share-said").textContent !== "");
      assert.equal(await page.textContent("#share-said"), "Copied a link that opens this configuration as it is now; opened on this run server, Run sets it up there.");
      link = await page.evaluate(() => navigator.clipboard.readText());
    });
    // Opened, it is planned on the page at once, as any configuration there is, and nothing
    // is asked of the server until Run makes its run.
    const runs = (await served.api("api/runs")).map((r) => r.id);
    const asked = [];
    const prepare = (page) => page.on("request", (r) => r.method() === "POST" && asked.push(new URL(r.url()).pathname));
    await lib.withPage(browser, served.url, "editor-server-opened", { query: link, prepare }, async (page) => {
      await lib.waitReady(page);
      assert.equal(await page.inputValue("#editor"), text);
      assert.equal(await page.inputValue("#example"), "opened:shared.toml");
      assert.ok(await page.isHidden("#changes"));
      // Its run, not the first example's: 0.45 s where that is 0.6 s.
      const steps = await total(page);
      assert.ok(steps > 0 && steps < first, `${steps} steps, the first example's ${first}`);
      await lib.sleep(500);
      assert.deepEqual(asked.filter((path) => path.startsWith("/api/runs")), []);
      assert.deepEqual((await served.api("api/runs")).map((r) => r.id), runs);
      // Run sets it up on the server, as the file it is listed as.
      const ran = await lib.statusMark(page);
      await page.click("#tab-run");
      await page.click("#run");
      await lib.waitStatus(page, "Running", { since: ran });
      const run = (await served.api("api/runs")).find((r) => !runs.includes(r.id));
      assert.equal(run.name, "shared.toml");
      assert.equal(await served.api(`api/runs/${run.id}/config`), text);
    });
  } finally {
    served.stop();
  }
});

/// A thin layer no rock could be (vs over 0.87 vp), which a sphere covers whole: the page
/// can't plan it, and a run server's page sets it up there, paused, to show it (remote.js's
/// `setUpToShow`). runs.test.mjs's `hidden`.
const HIDDEN = [
  "[grid]\npoints = [41, 37, 33]\nspacing = 10.0\n[time]\nduration = 0.05",
  "[boundary]\npml_width = 6\nfree_surface = true\n[model]\ninterfaces = \"nodes\"",
  ...[
    [0, 2000, 1000, 2000],
    [95, 4800, 4500, 2600],
    [115, 2200, 1100, 2050],
  ].map(([top, vp, vs, rho]) => `[[model.layer]]\ntop = ${top}.0\nvp = ${vp}.0\nvs = ${vs}.0\nrho = ${rho}.0`),
  "[[model.sphere]]\ncenter = [200.0, 180.0, 105.0]\nradius = 270.2313823384332\nvp = 2500.0\nvs = 1300.0\nrho = 2100.0",
  '[[source]]\nposition = [200.0, 180.0, 160.0]\nexplosion = 1e12\nwavelet = { kind = "ricker", frequency = 25.0 }',
  '[receivers]\ncomponents = ["vz"]\n[[receivers.line]]\nfrom = [80.0, 180.0, 0.0]\nto = [320.0, 180.0, 0.0]\ncount = 9',
].join("\n");

test("on a run server's page, a link the page can't plan waits for Apply, which sets it up there to show it", { ...SLOW, skip: unbuilt }, async () => {
  const served = await runServer();
  try {
    const runs = (await served.api("api/runs")).map((r) => r.id);
    const asked = [];
    const prepare = (page) => page.on("request", (r) => r.method() !== "GET" && asked.push(`${r.method()} ${new URL(r.url()).pathname}`));
    const query = `#config=${payload(Buffer.from(HIDDEN))}`;
    await lib.withPage(browser, served.url, "editor-server-waits", { query, prepare }, async (page) => {
      await lib.waitUntil(page, "the link waiting", () => !document.querySelector("#changes").hidden);
      assert.equal(await page.inputValue("#editor"), HIDDEN);
      assert.equal(await page.inputValue("#example"), "opened:shared.toml");
      assert.equal(await page.textContent("#changes-said"), "From a link, not set up yet");
      await lib.sleep(500);
      assert.deepEqual(asked.filter((what) => what.includes("/api/runs")), []);
      assert.deepEqual((await served.api("api/runs")).map((r) => r.id), runs);
      // Applied, the server sets it up, paused, to show it: a run nobody has started.
      const mark = await lib.statusMark(page);
      await page.click("#apply");
      await lib.waitStatus(page, "Ready to run", { since: mark });
      assert.ok(await page.isHidden("#changes"));
      const run = (await served.api("api/runs")).find((r) => !runs.includes(r.id));
      assert.equal(run.name, "shared.toml");
      assert.deepEqual([run.phase, run.started], ["paused", false]);
    });
  } finally {
    served.stop();
  }
});

test("a configuration that doesn't read says where under the editor once typing rests, and Show selects the place", SLOW, () =>
  withPage("error", {}, async (page) => {
    await lib.waitReady(page);
    await page.click("#tab-settings");
    const editor = page.locator("#editor");
    const line = () => page.textContent("#editor-error");
    // Heard politely as it changes, and nothing while the text reads.
    assert.equal(await page.getAttribute("#editor-error", "role"), "status");
    assert.equal(await page.getAttribute("#editor", "aria-describedby"), "editor-error");
    assert.equal(await line(), "");
    assert.ok(await page.isHidden("#editor-show"));
    // Words of more than one byte, and a character of two UTF-16 units, above the mistake,
    // and CRLF line ends, which the textarea's value has as LF.
    const text = FIRST.replace(/^# An explosion/, "# ρ in kg/m³, 😀\n# An explosion");
    await page.fill("#editor", text.replace(/\n/g, "\r\n"));
    assert.equal(await page.inputValue("#editor"), text);
    // A key typed where the caret is makes a key the configuration doesn't have.
    const at = text.indexOf("\nduration = ") + "\nduration".length;
    await editor.evaluate((e, at) => {
      e.focus();
      e.setSelectionRange(at, at);
      // When the line under the editor changes, and when a key last changed the text.
      window.__said = [];
      const said = document.querySelector("#editor-error");
      new MutationObserver(() => window.__said.push({ at: performance.now(), text: said.textContent })).observe(said, {
        childList: true,
        characterData: true,
        subtree: true,
      });
      e.addEventListener("input", () => (window.__typed = performance.now()));
    }, at);
    await page.keyboard.type("x");
    await lib.waitUntil(page, "the line under the editor", () => window.__said.length > 0);
    const [said, typed] = await page.evaluate(() => [window.__said, window.__typed]);
    const why = "Line 23, column 1: unknown field `durationx`, expected one of `duration`, `dt`, `courant`";
    assert.deepEqual(said.map((s) => s.text), [why]);
    // Once typing has rested a second, not as the key was typed, and the caret left after it.
    assert.ok(said[0].at - typed >= 990, `said ${Math.round(said[0].at - typed)} ms after the key`);
    assert.deepEqual(await editor.evaluate((e) => [document.activeElement === e, e.selectionStart, e.selectionEnd]), [true, at + 1, at + 1]);
    assert.equal(await page.getAttribute("#editor", "aria-invalid"), "true");
    assert.equal(await page.textContent("#settings-error"), `The form follows the configuration once it reads: ${why}`);
    // Show selects the place, with the focus, the editor scrolled to it.
    await editor.evaluate((e) => {
      e.setSelectionRange(0, 0);
      e.scrollTop = 0;
      e.blur();
    });
    await page.click("#editor-show");
    const shown = await editor.evaluate((e) => ({
      focused: document.activeElement === e,
      selected: e.value.slice(e.selectionStart, e.selectionEnd),
      from: e.selectionStart,
      scrolled: e.scrollTop,
    }));
    assert.deepEqual(shown, { focused: true, selected: "durationx", from: at - "duration".length, scrolled: shown.scrolled });
    assert.ok(shown.scrolled > 0, "the editor scrolled to line 23");
    // Typed over, mended: the line goes, and so do Show and the editor's invalid mark.
    await page.keyboard.type("duration");
    await lib.waitUntil(page, "the line emptied", () => document.querySelector("#editor-error").textContent === "");
    assert.ok(await page.isHidden("#editor-show"));
    assert.equal(await page.getAttribute("#editor", "aria-invalid"), null);
    assert.equal(await page.inputValue("#editor"), text);
    // TOML itself broken: a table's header left open. The place is where its `]` should be,
    // an empty selection, so Show puts the caret there.
    await page.fill("#editor", text.replace("[time]", "[time"));
    await lib.waitUntil(page, "the parse error", () => document.querySelector("#editor-error").textContent !== "");
    assert.equal(await line(), "Line 22, column 6: unclosed table, expected `]`");
    await page.click("#editor-show");
    const header = text.indexOf("[time]") + "[time".length;
    assert.deepEqual(await editor.evaluate((e) => [document.activeElement === e, e.selectionStart, e.selectionEnd]), [true, header, header]);
    // A reason with no one place is said without Show.
    await page.fill("#editor", text.replace("count = 71", "count = 0"));
    await lib.waitUntil(page, "the reason", () => !document.querySelector("#editor-error").textContent.startsWith("Line "));
    assert.equal(await line(), "a receiver line needs a count of at least 1");
    assert.ok(await page.isHidden("#editor-show"));
  }),
);
