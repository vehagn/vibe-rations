// The page's solver speed by thread count: `node web/e2e/speeds.mjs <config.toml>…` (THREADS=1,2,4
// by default, SECONDS=7 a run) sets each configuration up in the built page, cross-origin
// isolated, with `?threads=N`, its duration made 20 s, and runs it with Live pictures off (no
// pacing, chunks of half a second), then prints the speed line. Not a test: speeds depend on
// the machine and what else runs on it. It measured decision D13's limits (docs/notes/page.md,
// "Threads by the run's size"; the research log's entry of 2026-12-09).

import { readFileSync } from "node:fs";
import * as lib from "./lib.mjs";

const { chromium } = lib.playwright();
const server = await lib.servePage();
const browser = await chromium.launch();
const threads = (process.env.THREADS ?? "1,2,4").split(",").map(Number);
try {
  for (const path of process.argv.slice(2)) {
    const toml = readFileSync(path, "utf8").replace(/^duration = [0-9.]+/m, "duration = 20.0");
    const row = [];
    for (const n of threads) {
      const { page, context } = await lib.openPage(browser, server.url, { query: `?threads=${n}` });
      try {
        await lib.waitReady(page, { timeout: 60_000 });
        const mark = await lib.statusMark(page);
        await lib.applyConfig(page, toml);
        await lib.waitStatus(page, "Ready to run", { since: mark, timeout: 120_000 });
        await page.click("#tab-run");
        await page.uncheck("#live");
        await page.click("#run");
        await lib.sleep(Number(process.env.SECONDS ?? 7) * 1000);
        row.push(`${await page.textContent("#stat-threads")} thread(s): ${await page.textContent("#stat-speed")}`);
      } finally {
        await context.close();
      }
    }
    console.log(`${path}: ${row.join(", ")}`);
  }
} finally {
  await browser.close();
  server.server.closeAllConnections();
  server.server.close();
}
