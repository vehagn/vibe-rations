// What the end-to-end tests share: Playwright, a server for the built page, and ways to look
// at the page. The page under test is web/dist (WEB_DIST overrides it), served the way
// production serves it (serve.mjs).

import { execFileSync } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { DIST, serve } from "./serve.mjs";

/// Generous, for shared CPUs: a step that fails, fails long before these.
export const TIMEOUT = 60_000;
export const OUT = fileURLToPath(new URL("out/", import.meta.url));

/// Playwright, with no package.json in the repository: wherever Node finds it (NODE_PATH),
/// else in npm's global modules.
export function playwright() {
  const require = createRequire(import.meta.url);
  try {
    return require("playwright");
  } catch {
    const global = execFileSync("npm", ["root", "-g"], { encoding: "utf8" }).trim();
    try {
      return require(join(global, "playwright"));
    } catch {
      throw new Error(
        `Playwright isn't installed: \`npm install --global playwright@1.63.0\` and ` +
          `\`playwright install chromium\` (looked in NODE_PATH and ${global})`,
      );
    }
  }
}

/// Serves the page; `plain` without the isolation headers. Close it with `server.close()`.
export function servePage({ plain = false } = {}) {
  return serve({ root: process.env.WEB_DIST ?? DIST, port: 0, plain });
}

/// A new page at `url` (with `query`, e.g. "?threads=1"), in a context of its own, with its
/// unexpected errors collected and its status lines and error messages logged.
export async function openPage(browser, url, { query = "", viewport = { width: 1280, height: 900 } } = {}) {
  const context = await browser.newContext({ viewport, deviceScaleFactor: 1 });
  context.setDefaultTimeout(TIMEOUT);
  const page = await context.newPage();
  const errors = pageErrors(page);
  // Every status the page shows, in order, so a test can wait for one that follows an action
  // even when the line already read the same before it; and every message the error box
  // shows, so one that comes and goes between two looks is still caught.
  await page.addInitScript(() => {
    window.__statuses = [];
    window.__errors = [];
    const watch = () => {
      const status = document.querySelector("#status");
      const box = document.querySelector("#error");
      const observe = (node, record, options) => {
        record();
        new MutationObserver(record).observe(node, { childList: true, characterData: true, subtree: true, ...options });
      };
      observe(status, () => window.__statuses.push(status.textContent));
      // The box shows and hides through its `hidden` attribute.
      const shown = () => {
        if (!box.hidden && window.__errors.at(-1) !== box.textContent) window.__errors.push(box.textContent);
      };
      observe(box, shown, { attributeFilter: ["hidden"] });
    };
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", watch);
    else watch();
  });
  await page.goto(new URL(query, url).href);
  return { page, context, errors };
}

/// Errors the page runs into, as they happen: uncaught exceptions, console errors (the
/// workers' too) and failed requests. A static server has no /api/info, which the page asks
/// for to find out whether `vibe-rations serve` served it; that 404 is expected.
export function pageErrors(page) {
  const errors = [];
  const expected = (url) => new URL(url).pathname === "/api/info";
  const consoleError = (where) => (message) => {
    if (message.type() !== "error") return;
    const { url } = message.location();
    if (url && expected(url) && /404/.test(message.text())) return;
    errors.push(`${where} console: ${message.text()}`);
  };
  page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
  page.on("console", consoleError("page"));
  page.on("worker", (worker) => worker.on("console", consoleError(`worker ${worker.url()}`)));
  page.on("response", (r) => {
    if (r.status() >= 400 && !(r.status() === 404 && expected(r.url()))) errors.push(`HTTP ${r.status()} ${r.url()}`);
  });
  page.on("requestfailed", (r) => errors.push(`request failed: ${r.url()} ${r.failure()?.errorText}`));
  return errors;
}

/// Where the status log stands: pass it to `waitStatus` as `since` before an action.
export const statusMark = (page) => page.evaluate(() => window.__statuses.length);

/// The messages the error box has shown, in order.
export const shownErrors = (page) => page.evaluate(() => window.__errors);

/// Waits until the status line has read `text` (at or after the mark `since`). Fails at once
/// if the error box has shown a message, unless `error` says one is expected.
export async function waitStatus(page, text, { since = 0, timeout = TIMEOUT, error = false } = {}) {
  try {
    await page.waitForFunction(
      ({ text, since, error }) => {
        if (!error && window.__errors.length) throw new Error(`the page shows an error: ${window.__errors.join("; ")}`);
        return window.__statuses.slice(since).includes(text);
      },
      { text, since, error },
      { timeout, polling: 50 },
    );
  } catch (e) {
    const seen = await page.evaluate(() => window.__statuses).catch(() => []);
    throw new Error(`waiting for the status "${text}": ${e.message.split("\n")[0]}; statuses seen: ${JSON.stringify(seen)}`);
  }
}

/// The step the run has reached, from "step / total".
export const step = async (page) => Number((await page.textContent("#stat-step")).split("/")[0]);

/// How many different colours the middle of a canvas shows, away from the axes and labels: a
/// few for a blank picture, hundreds for a wavefield or a filled-in gather.
export function canvasColours(page, selector) {
  return page.$eval(selector, (canvas) => {
    const [w, h] = [Math.round(canvas.width / 2), Math.round(canvas.height / 2)];
    if (!w || !h) return 0;
    const { data } = canvas.getContext("2d").getImageData(Math.round(w / 2), Math.round(h / 2), w, h);
    const seen = new Set();
    for (let i = 0; i < data.length; i += 4) seen.add(((data[i] << 24) | (data[i + 1] << 16) | (data[i + 2] << 8) | data[i + 3]) >>> 0);
    return seen.size;
  });
}

/// Puts a configuration in the editor (Settings tab) and applies it.
export async function applyConfig(page, toml) {
  await page.click("#tab-settings");
  await page.fill("#editor", toml);
  await page.click("#apply");
}

/// Empties web/e2e/out/, so what is there afterwards is this run's.
export function clearScreenshots() {
  rmSync(OUT, { recursive: true, force: true });
}

/// A full-page screenshot in web/e2e/out/, to look at when a test fails or the page changes.
export async function screenshot(page, name) {
  mkdirSync(OUT, { recursive: true });
  await page.screenshot({ path: join(OUT, `${name}.png`), fullPage: true });
}
