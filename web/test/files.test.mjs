// The model files' cache (web/www/files.js) in Node, with a fetch that counts what it is asked
// for: each file fetched once, the visitor's in place of the examples', and failures that name
// the file.

import assert from "node:assert/strict";
import { test } from "node:test";
import { ModelFileCache } from "../www/files.js";

/// A fetch over `served` ({path: bytes}, the rest 404), and the URLs it was asked for; `down`
/// makes it fail as a lost connection does.
function server(served) {
  const asked = [];
  const state = { down: false };
  const get = async (url) => {
    asked.push(new URL(url).pathname);
    if (state.down) throw new TypeError("Failed to fetch");
    const bytes = served[new URL(url).pathname];
    return bytes
      ? { ok: true, status: 200, statusText: "OK", arrayBuffer: async () => bytes.buffer }
      : { ok: false, status: 404, statusText: "Not Found", arrayBuffer: async () => new ArrayBuffer(0) };
  };
  return { get, asked, state };
}

const base = new URL("http://page.test/examples/");

test("a model file is fetched once, beside the examples, by the name the configuration gives", async () => {
  const s = server({ "/examples/m/vp.npy": new Uint8Array([1, 2, 3]), "/examples/m/vs.npy": new Uint8Array([4]) });
  const files = new ModelFileCache(base, s.get);
  assert.deepEqual(await files.get("m/vp.npy"), new Uint8Array([1, 2, 3]));
  const pairs = await files.all(["m/vp.npy", "m/vs.npy"]);
  assert.deepEqual(pairs, [
    ["m/vp.npy", new Uint8Array([1, 2, 3])],
    ["m/vs.npy", new Uint8Array([4])],
  ]);
  // Asked for at once, fetched once.
  await Promise.all([files.get("m/vs.npy"), files.get("m/vs.npy")]);
  assert.deepEqual(s.asked, ["/examples/m/vp.npy", "/examples/m/vs.npy"]);
});

test("the visitor's own file takes the place of the example's", async () => {
  const s = server({ "/examples/m/vp.npy": new Uint8Array([1]) });
  const files = new ModelFileCache(base, s.get);
  files.open("m/vp.npy", new Uint8Array([9, 9]));
  files.open("mine/rho.npy", new Uint8Array([7]));
  assert.ok(files.opened("m/vp.npy"));
  assert.deepEqual(await files.all(["m/vp.npy", "mine/rho.npy"]), [
    ["m/vp.npy", new Uint8Array([9, 9])],
    ["mine/rho.npy", new Uint8Array([7])],
  ]);
  assert.deepEqual(s.asked, []);
  assert.deepEqual(files.openedFiles().map(([name]) => name), ["m/vp.npy", "mine/rho.npy"]);
});

test("a file that isn't there is named, and asked for again only after a lost connection", async () => {
  const s = server({ "/examples/m/vp.npy": new Uint8Array([1]) });
  const files = new ModelFileCache(base, s.get);
  await assert.rejects(files.get("m/rho.npy"), /^Error: fetching the model file m\/rho\.npy: 404 Not Found; open it with the configuration \(Open files…\)$/);
  // Not there: not asked for on every keystroke that plans again.
  await assert.rejects(files.get("m/rho.npy"), /404/);
  assert.deepEqual(s.asked, ["/examples/m/rho.npy"]);
  // Until the visitor opens it.
  files.open("m/rho.npy", new Uint8Array([5]));
  assert.deepEqual(await files.get("m/rho.npy"), new Uint8Array([5]));
  // A lost connection is tried again.
  s.state.down = true;
  await assert.rejects(files.get("m/vs.npy"), /^Error: fetching the model file m\/vs\.npy: Failed to fetch$/);
  s.state.down = false;
  await assert.rejects(files.get("m/vs.npy"), /404/);
  assert.deepEqual(s.asked, ["/examples/m/rho.npy", "/examples/m/vs.npy", "/examples/m/vs.npy"]);
});

test("only names relative to the configuration, inside its directory, are fetched", async () => {
  const s = server({ "/examples/m/vp.npy": new Uint8Array([1]) });
  const files = new ModelFileCache(base, s.get);
  for (const name of [
    "../index.html",
    "../api/runs",
    "../../../../etc/passwd",
    "m/../../x.npy",
    "/etc/passwd",
    "//evil.test/vp.npy",
    "https://example.com/vp.npy",
    "data:application/octet-stream;base64,AAAA",
    "C:\\models\\vp.npy",
    "m//vp.npy",
    "",
  ]) {
    await assert.rejects(files.get(name), (e) => e.message.includes(`model file ${name} `) && /relative to the configuration/.test(e.message), name);
  }
  assert.deepEqual(s.asked, []);
  // Each segment is a name, never part of the URL's syntax: "%2e%2e" isn't "..", "?" no query.
  await assert.rejects(files.get("%2e%2e/index.html"), /404/);
  await assert.rejects(files.get("m/vp.npy?x=1"), /404/);
  await assert.rejects(files.get("m/vp.npy#x"), /404/);
  assert.deepEqual(s.asked, ["/examples/%252e%252e/index.html", "/examples/m/vp.npy%3Fx%3D1", "/examples/m/vp.npy%23x"]);
  // The visitor's own, by any name, is no fetch.
  files.open("/data/vp.npy", new Uint8Array([3]));
  assert.deepEqual(await files.get("/data/vp.npy"), new Uint8Array([3]));
});

test("a failure is the name's own: another name for the same file is asked for, and named", async () => {
  const s = server({});
  const files = new ModelFileCache(base, s.get);
  await assert.rejects(files.get("m/rho.npy"), /^Error: fetching the model file m\/rho\.npy: 404/);
  await assert.rejects(files.get("./m/rho.npy"), /^Error: fetching the model file \.\/m\/rho\.npy: 404/);
  assert.deepEqual(s.asked, ["/examples/m/rho.npy", "/examples/m/rho.npy"]);
});
