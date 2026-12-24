// What the end-to-end tests share: Playwright, a server for the built page, and ways to look
// at the page. The page under test is web/dist (WEB_DIST overrides it), served the way
// production serves it (serve.mjs).

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { DIST, serve } from "./serve.mjs";

/// Generous, for shared CPUs: a step that fails, fails long before these.
export const TIMEOUT = 60_000;
/// For a page to set up its first configuration: under a second here even with every core
/// busy, so a page that never gets ready fails in seconds rather than minutes.
export const READY_TIMEOUT = 20_000;
export const OUT = fileURLToPath(new URL("out/", import.meta.url));

/// Playwright, with no package.json in the repository: wherever Node finds it (NODE_PATH),
/// else in npm's global modules.
export function playwright() {
  const require = createRequire(import.meta.url);
  try {
    return require("playwright");
  } catch {}
  let global;
  try {
    global = execFileSync("npm", ["root", "-g"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
    return require(join(global, "playwright"));
  } catch {
    throw new Error(
      "Playwright isn't installed: `npm install --global playwright@1.63.0` and " +
        `\`playwright install chromium\` (looked in NODE_PATH and ${global ?? "npm's global modules, but npm wasn't found"})`,
    );
  }
}

/// Serves the page; `plain` without the isolation headers. Close it with `server.close()`.
export function servePage({ plain = false } = {}) {
  return serve({ root: process.env.WEB_DIST ?? DIST, port: 0, plain });
}

/// For each open page, a promise that rejects with the first unexpected error it runs into, so
/// that a wait gives up at once and says why.
const failures = new WeakMap();

/// A new page at `url` (with `query`, e.g. "?threads=1"), in a context of its own, with its
/// unexpected errors collected (`allow` matches those a test causes on purpose) and its
/// status lines and error messages logged. `context` has more options for the context
/// (`reducedMotion`, say), and `prepare(page)` runs before the page loads (to route its
/// requests, say). Small examples play by themselves when chosen; the page is opened with
/// ?autoplay=0, so that a test starts paused, unless `autoplay` says otherwise.
export async function openPage(
  browser,
  url,
  { query = "", viewport = { width: 1280, height: 900 }, allow = null, context: more = {}, prepare = null, autoplay = false } = {},
) {
  const context = await browser.newContext({ viewport, deviceScaleFactor: 1, ...more });
  context.setDefaultTimeout(TIMEOUT);
  const page = await context.newPage();
  const errors = pageErrors(page, allow);
  await prepare?.(page);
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
  const target = new URL(query, url);
  if (!autoplay && !target.searchParams.has("autoplay")) target.searchParams.set("autoplay", "0");
  // ?debug's hooks (window.__vr), which change nothing the visitor sees, on every page: a test
  // pauses a run at a step through them (runTo).
  if (!target.searchParams.has("debug")) target.searchParams.set("debug", "");
  await page.goto(target.href);
  return { page, context, errors };
}

/// Errors the page runs into, as they happen: uncaught exceptions, console errors (the
/// workers' too) and failed requests, except those `allow` (a RegExp) matches. None is
/// expected: the page finds out whether `vibe-rations serve` served it from mode.json, which
/// a static host has too, and asks nothing under /api/ of one.
export function pageErrors(page, allow = null) {
  const errors = [];
  let fail;
  const failed = new Promise((_, reject) => (fail = reject));
  failed.catch(() => {}); // a page with no waits left may still run into one
  failures.set(page, failed);
  const add = (error) => {
    if (allow?.test(error)) return;
    errors.push(error);
    fail(new Error(`the page ran into an error: ${error}`));
  };
  const consoleError = (where) => (message) => {
    if (message.type() !== "error") return;
    const { url } = message.location();
    add(`${where} console: ${message.text()}${url ? ` (${url})` : ""}`);
  };
  page.on("pageerror", (e) => add(`pageerror: ${e.message}`));
  page.on("console", consoleError("page"));
  page.on("worker", (worker) => worker.on("console", consoleError(`worker ${worker.url()}`)));
  page.on("response", (r) => {
    if (r.status() >= 400) add(`HTTP ${r.status()} ${r.url()}`);
  });
  page.on("requestfailed", (r) => add(`request failed: ${r.method()} ${r.url()} ${r.failure()?.errorText}`));
  return errors;
}

/// Where the status log stands: pass it to `waitStatus` as `since` before an action.
export const statusMark = (page) => page.evaluate(() => window.__statuses.length);

/// The messages the error box has shown, in order.
export const shownErrors = (page) => page.evaluate(() => window.__errors);

/// Waits until the page reaches `goal`: `{ status, since }`, the status line has read `status`
/// at or after the mark `since`; `{ step }`, the run has reached that step. Gives up at once
/// when the page runs into an error or, unless `error` says one is expected, when the error
/// box shows; the message says how far the page got.
async function waitFor(page, what, goal, { timeout = TIMEOUT, error = false } = {}) {
  try {
    await Promise.race([
      page.waitForFunction(
        ({ goal, error }) => {
          if (!error && window.__errors.length) throw new Error(`the page shows an error: ${window.__errors.join("; ")}`);
          if ("status" in goal) return window.__statuses.slice(goal.since).includes(goal.status);
          return Number(document.querySelector("#stat-step").textContent.split("/")[0]) >= goal.step;
        },
        { goal, error },
        { timeout, polling: 50 },
      ),
      // A page that openPage didn't open has no errors collected: nothing to give up on.
      failures.get(page) ?? new Promise(() => {}),
    ]);
  } catch (e) {
    const [statuses, step] = await Promise.all([
      page.evaluate(() => window.__statuses).catch(() => []),
      page.evaluate(() => document.querySelector("#stat-step")?.textContent).catch(() => undefined),
    ]);
    throw new Error(`waiting for ${what}: ${e.message.split("\n")[0]}; statuses seen: ${JSON.stringify(statuses)}; step ${step}`);
  }
}

/// Waits until `predicate(arg)` holds in the page (`what` says what for, if it fails), giving
/// up at once when the page runs into an error; resolves to what it returned, as JSON (what
/// the page held at that moment, in one look).
export async function waitUntil(page, what, predicate, arg, { timeout = TIMEOUT } = {}) {
  try {
    const held = await Promise.race([
      page.waitForFunction(predicate, arg, { timeout, polling: 50 }),
      failures.get(page) ?? new Promise(() => {}),
    ]);
    return await held.jsonValue().catch(() => undefined);
  } catch (e) {
    const statuses = await page.evaluate(() => window.__statuses).catch(() => []);
    throw new Error(`waiting for ${what}: ${e.message.split("\n")[0]}; statuses seen: ${JSON.stringify(statuses)}`);
  }
}

/// Waits until the status line has read `text` (at or after the mark `since`).
export const waitStatus = (page, text, { since = 0, ...options } = {}) =>
  waitFor(page, `the status "${text}"`, { status: text, since }, options);

/// Waits for the page to set up its first configuration.
export const waitReady = (page, { timeout = READY_TIMEOUT } = {}) => waitStatus(page, "Ready to run", { timeout });

/// Waits until the run has reached step `n`.
export const waitStep = (page, n, options) => waitFor(page, `step ${n}`, { step: n }, options);

/// Runs the run (`press`, Run by default, which may read Resume or Run again) until step `n`
/// and waits for it to pause there. The browser's solver pauses itself at the step (?debug's
/// `pauseAt`, which openPage asks for), so the pause lands on step `n` however
/// slow the machine: a test that pressed Pause once it saw a step could find the run over by
/// then, on a slow runner, and Run again it. Not for a run server's runs, which run on.
export async function runTo(page, n, { press = () => page.click("#run"), ...options } = {}) {
  const since = await statusMark(page);
  await page.evaluate((step) => {
    if (!window.__vr) throw new Error("runTo needs ?debug in the page's address");
    window.__vr.pauseAt(step);
  }, n);
  await press();
  await waitStatus(page, "Paused", { since, ...options });
  const [step] = await steps(page);
  if (step !== n) throw new Error(`the run paused at step ${step}, not ${n}`);
}

/// The step the run has reached and how many it has, from "step / total".
export const steps = async (page) => (await page.textContent("#stat-step")).split("/").map(Number);

/// How many different colours the middle of a canvas shows, away from the axes and labels:
/// dozens for a blank section (about 55; one for a blank gather), hundreds for a wavefield or
/// a filled-in gather.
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

/// A hash of every pixel of a canvas: two pictures that differ anywhere hash apart.
export function canvasHash(page, selector) {
  return page.$eval(selector, (canvas) => {
    const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
    let hash = 2166136261;
    for (let i = 0; i < data.length; i++) hash = Math.imul(hash ^ data[i], 16777619);
    return hash >>> 0;
  });
}

/// The mean relative luminance (0 black, 1 white; WCAG's) of a canvas's middle half, where a
/// section's picture is: about 1 for a light map's quiet wavefield, near 0.1 for the dark map.
export function meanLuminance(page, selector) {
  return page.$eval(selector, (canvas) => {
    const [w, h] = [Math.round(canvas.width / 2), Math.round(canvas.height / 2)];
    const { data } = canvas.getContext("2d").getImageData(Math.round(w / 2), Math.round(h / 2), w, h);
    const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    let sum = 0;
    for (let i = 0; i < data.length; i += 4) {
      sum += 0.2126 * linear(data[i]) + 0.7152 * linear(data[i + 1]) + 0.0722 * linear(data[i + 2]);
    }
    return sum / (data.length / 4);
  });
}

/// The luminance of the lightest hundredth of a canvas's middle, which tells a light map from
/// a dark one whichever step a run was paused on: a light picture is near white where the
/// wave crosses zero (0.82 at least over the first example's run), and a dark one's lightest
/// are its peaks (0.39 at most). The mean doesn't: a light picture's falls from 0.91 to 0.36
/// as the wave fills it, and is above 0.65 only before step 192 of 927 and from 754, so a
/// pause that a busy machine lands late failed a check of it.
export function lightestLuminance(page, selector) {
  return page.$eval(selector, (canvas) => {
    const [w, h] = [Math.round(canvas.width / 2), Math.round(canvas.height / 2)];
    const { data } = canvas.getContext("2d").getImageData(Math.round(w / 2), Math.round(h / 2), w, h);
    const linear = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    const luminance = new Float32Array(data.length / 4);
    for (let i = 0; i < data.length; i += 4) {
      luminance[i / 4] = 0.2126 * linear(data[i]) + 0.7152 * linear(data[i + 1]) + 0.0722 * linear(data[i + 2]);
    }
    luminance.sort();
    return luminance[Math.floor(0.99 * (luminance.length - 1))];
  });
}

/// Puts a configuration in the editor (Settings tab) and applies it.
export async function applyConfig(page, toml) {
  await page.click("#tab-settings");
  await page.fill("#editor", toml);
  await page.click("#apply");
}

/// Sets up the explosion example (loaded already) on a grid of 241 × 241 × 81 nodes: its run
/// fits the browser (459 MiB), its inversion doesn't (4.75 GiB of the 3.88 a browser gives).
export async function applyTooLarge(page) {
  const toml = await page.inputValue("#editor");
  const larger = toml.replace("points = [101, 101, 67]", "points = [241, 241, 81]");
  assert.notEqual(larger, toml, "the explosion's grid isn't [101, 101, 67]");
  const mark = await statusMark(page);
  await applyConfig(page, larger);
  await waitStatus(page, "Ready to run", { since: mark });
}

/// A full-page screenshot in web/e2e/out/, to look at when a test fails or the page changes.
export async function screenshot(page, name) {
  mkdirSync(OUT, { recursive: true });
  await page.screenshot({ path: join(OUT, `${name}.png`), fullPage: true });
}

/// Opens the page, runs `check` on it, and fails on any unexpected error it ran into or any
/// message in the error box (unless `expectError`); the state it ends in (or fails in) is
/// saved as `name`.png. `options` go to `openPage`.
export async function withPage(browser, url, name, { expectError = false, ...options }, check) {
  const { page, context, errors } = await openPage(browser, url, options);
  try {
    await check(page);
    if (!expectError) assert.deepEqual(await shownErrors(page), [], "the page showed an error");
    await screenshot(page, name);
  } catch (e) {
    await screenshot(page, `${name}-failed`).catch(() => {});
    // What the page ran into is most often why the check failed.
    if (errors.length) e.message += `\nunexpected errors: ${JSON.stringify(errors)}`;
    throw e;
  } finally {
    await context.close();
  }
  assert.deepEqual(errors, [], "unexpected errors");
}

/// Waits `ms` milliseconds.
export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
