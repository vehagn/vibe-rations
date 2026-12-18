// A configuration in the page's address (web/www/share.js), in Node, whose CompressionStream
// and DecompressionStream are the browser's API: every example and texts with multi-byte
// characters, CRLF and a BOM come back as they went; base64url follows RFC 4648's test
// vectors; and garbage, a text that isn't UTF-8, and a bomb are refused, the bomb read no
// further than the bound and fed to the decompressor a slice at a time.

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { deflateRawSync } from "node:zlib";
import { KEY, LIMIT, Refused, decode, encode, fromBase64url, payloadOf, toBase64url } from "../www/share.js";

const EXAMPLES = new URL("../../examples/", import.meta.url);
const examples = () =>
  readdirSync(EXAMPLES)
    .filter((f) => f.endsWith(".toml"))
    .map((f) => [f, readFileSync(new URL(f, EXAMPLES), "utf8")]);

/// Raw DEFLATE bytes as a link's payload, made by zlib rather than the page.
const deflated = (bytes) => toBase64url(deflateRawSync(bytes, { level: 9 }));

/// Whether `promise` is refused with a message matching `pattern`.
async function refused(promise, pattern) {
  await assert.rejects(promise, (e) => {
    assert.ok(e instanceof Refused, `${e?.constructor?.name}: ${e?.message}`);
    assert.match(e.message, pattern);
    return true;
  });
}

test("every example comes back from its link as it was, shorter than itself", async () => {
  const all = examples();
  assert.ok(all.length >= 10, `${all.length} examples`);
  for (const [name, text] of all) {
    const payload = await encode(text);
    assert.match(payload, /^[A-Za-z0-9_-]+$/, `${name}: base64url without padding`);
    assert.ok(payload.length < text.length, `${name}: ${payload.length} characters for ${text.length}`);
    assert.equal(await decode(payload), text, name);
  }
});

test("multi-byte characters, CRLF line ends and a BOM come back as they were", async () => {
  for (const text of [
    "# Ångström, ρ in kg/m³ – 😀\n[grid]\npoints = [101, 1, 101]\n",
    "[grid]\r\npoints = [101, 1, 101]\r\n# a lone CR\r stays\n",
    "\ufeff# starts with a BOM\n[time]\nduration = 0.5\n",
  ]) {
    assert.equal(await decode(await encode(text)), text);
  }
});

test("a link's payload is what follows #config=, and nothing else is one", () => {
  assert.equal(KEY, "config");
  assert.equal(payloadOf("#config=abc_-"), "abc_-");
  assert.equal(payloadOf("#config="), "");
  for (const hash of ["", "#", "#configs=abc", "#other=abc", "#settings"]) assert.equal(payloadOf(hash), null, hash);
});

test("base64url is RFC 4648's, its padding left out, and read with or without it", () => {
  // Section 10's vectors, the padding (section 3.2) dropped.
  const vectors = [
    ["", ""],
    ["f", "Zg"],
    ["fo", "Zm8"],
    ["foo", "Zm9v"],
    ["foob", "Zm9vYg"],
    ["fooba", "Zm9vYmE"],
    ["foobar", "Zm9vYmFy"],
  ];
  for (const [plain, coded] of vectors) {
    const bytes = new TextEncoder().encode(plain);
    assert.equal(toBase64url(bytes), coded);
    assert.deepEqual(fromBase64url(coded), bytes);
  }
  assert.deepEqual(fromBase64url("Zg=="), new TextEncoder().encode("f"));
  // Values 62 and 63 are "-" and "_" (section 5's table), where base64 has "+" and "/".
  assert.equal(toBase64url(new Uint8Array([0xfb, 0xff])), "-_8");
  assert.deepEqual(fromBase64url("-_8"), new Uint8Array([0xfb, 0xff]));
  // Long enough to need more than one piece of String.fromCharCode.
  const many = Uint8Array.from({ length: 100_000 }, (_, i) => (i * 7919) % 256);
  assert.deepEqual(fromBase64url(toBase64url(many)), many);
});

test("garbage is refused in words", async () => {
  const payload = await encode("[grid]\npoints = [101, 1, 101]\n");
  const raw = fromBase64url(payload);
  // Outside base64url's alphabet: base64's own "+" and "/", and what a chat may leave on.
  for (const bad of ["Zm9v+v", "Zm9v/v", "abc!", `${payload}.`, "Zm 9v", "Zm9v%3D"]) {
    await refused(decode(bad), /isn't base64url/);
  }
  // A length no encoding gives.
  await refused(decode("Zm9vY"), /isn't base64url/);
  // Base64url, but not raw DEFLATE: plain text, and the stream cut short.
  await refused(decode(toBase64url(new TextEncoder().encode("plainly not compressed, as text"))), /doesn't decompress/);
  await refused(decode(toBase64url(raw.subarray(0, raw.length - 4))), /doesn't decompress/);
  // Nothing, or nothing but white space.
  await refused(decode(""), /holds no configuration/);
  await refused(decode(deflated(new TextEncoder().encode(" \n\t\n"))), /holds no configuration/);
});

test("a configuration that isn't UTF-8 is refused", async () => {
  for (const bytes of [[0xff, 0xfe, 0x41], [0x5b, 0xc3, 0x28, 0x5d], [0xed, 0xa0, 0x80]]) {
    await refused(decode(deflated(Buffer.from(bytes))), /isn't UTF-8/);
  }
});

test("a bomb is refused, read no further than about the bound", async () => {
  // 64 MiB of zeros in 65 KB: 87 KB of base64url, a link any browser takes.
  const bomb = deflated(Buffer.alloc(64 << 20));
  assert.ok(bomb.length < 100_000, `${bomb.length} characters`);
  // What the decompressor gives, counted as the page reads it.
  let given = 0;
  class Counted {
    constructor(format) {
      const inner = new DecompressionStream(format);
      this.writable = inner.writable;
      const count = new TransformStream({
        transform(chunk, controller) {
          given += chunk.byteLength;
          controller.enqueue(chunk);
        },
      });
      this.readable = inner.readable.pipeThrough(count);
    }
  }
  const started = performance.now();
  await refused(decode(bomb, { Decompression: Counted }), /more than 1 MiB/);
  // The bound, and what one slice of 1 KiB could add (1032 bytes a byte), at most.
  assert.ok(given > LIMIT && given <= LIMIT + 1032 * 1024 + (64 << 10), `${given} bytes read of 64 MiB`);
  assert.ok(performance.now() - started < 2000, `${Math.round(performance.now() - started)} ms`);
});

test("a bomb goes to the decompressor 1 KiB at a time", async () => {
  // What the decompressor gives can't show a payload written whole here: Node's inflates only
  // as its output is read. Chromium's decompresses a written chunk whole and queues all it
  // makes before the reader sees any, as the Compression Standard says (this bomb written
  // whole took 39–49 ms to refuse there against 6–9 ms in slices: its 64 MiB inflated). So
  // what decode writes is counted.
  const bomb = deflated(Buffer.alloc(64 << 20));
  const writes = [];
  class Fed {
    constructor(format) {
      const inner = new DecompressionStream(format);
      const feed = new TransformStream({
        transform(chunk, controller) {
          writes.push(chunk.byteLength);
          controller.enqueue(chunk);
        },
      });
      feed.readable.pipeTo(inner.writable).catch(() => {});
      this.writable = feed.writable;
      this.readable = inner.readable;
    }
  }
  await refused(decode(bomb, { Decompression: Fed }), /more than 1 MiB/);
  assert.ok(writes.length > 1 && Math.max(...writes) <= 1024, `writes of ${writes.join(", ")} bytes`);
});

test("the bound is LIMIT bytes of UTF-8, at both ends", async () => {
  // Three bytes a character: the bound falls on a character's edge.
  const at = "€".repeat(LIMIT / 4) + "a".repeat(LIMIT / 4);
  assert.equal(new TextEncoder().encode(at).length, LIMIT);
  assert.equal(await decode(await encode(at)), at);
  const over = `${at}b`;
  await assert.rejects(encode(over), /over the 1 MiB a link carries/);
  await refused(decode(deflated(Buffer.from(over))), /more than 1 MiB/);
  // A bound of its own: a small one refuses an example.
  const [, text] = examples()[0];
  await refused(decode(await encode(text), { limit: 1000 }), /more than 0\.98 KiB/);
});
