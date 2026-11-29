// The server's solver on the page (web/www/remote.js) in Node: which failures it tries again
// and how long it waits. The page against a real `vibe-rations serve` is web/e2e/server.test.mjs.

import assert from "node:assert/strict";
import { test } from "node:test";
import { RemoteSolver, backoff, transient } from "../www/remote.js";

test("a lost connection is worth trying again; the server's own answers are not", () => {
  // fetch's failure for want of a connection, and a tunnel's or proxy's gateway errors.
  assert.ok(transient(new TypeError("Failed to fetch")));
  for (const status of [502, 503, 504]) assert.ok(transient(Object.assign(new Error("gateway"), { status })));
  // The server answered: no such run, a conflict, a failure of its own.
  for (const status of [404, 409, 500]) assert.ok(!transient(Object.assign(new Error("answered"), { status })));
  assert.ok(!transient(new Error("no status")));
  assert.ok(!transient(undefined));
});

test("tries again after 0.5, 1, 2, 4 and 8 s, then every 10 s", () => {
  assert.deepEqual([1, 2, 3, 4, 5, 6, 7, 20].map(backoff), [500, 1000, 2000, 4000, 8000, 10_000, 10_000, 10_000]);
});

test("following a run says it is reconnecting, backs off, and goes on once answered", async () => {
  // No server here: the solver's first request fails at once, which it reports as it starts.
  const solver = new RemoteSolver();
  const sent = [];
  solver.onmessage = ({ data }) => sent.push(data);
  const results = [new TypeError("Failed to fetch"), new TypeError("Failed to fetch"), true, false];
  let calls = 0;
  const started = Date.now();
  await solver.follow(
    () => true,
    async () => {
      const r = results[calls++];
      if (r instanceof Error) throw r;
      return r;
    },
    () => 0,
  );
  assert.equal(calls, 4, "it stopped when the report said the run had ended");
  assert.deepEqual(
    sent.filter((m) => m.type === "reconnecting").map((m) => [m.attempt, m.message]),
    [
      [1, "Failed to fetch"],
      [2, "Failed to fetch"],
    ],
  );
  assert.ok(Date.now() - started >= backoff(1) + backoff(2) - 50, "it didn't back off");
  // Any other error ends it, for the caller to report.
  await assert.rejects(
    solver.follow(
      () => true,
      async () => {
        throw Object.assign(new Error("no run"), { status: 404 });
      },
      () => 0,
    ),
    /no run/,
  );
  solver.terminate();
});
