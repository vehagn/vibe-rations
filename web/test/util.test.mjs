// The page's formatting helpers (web/www/util.js) in Node: they only touch the document when
// called for elements, so the module imports without a browser.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  remember,
  bilinearAt,
  nearestAt,
  errorLine,
  exampleTitle,
  formatBytes,
  formatBytesPair,
  formatCount,
  formatDuration,
  formatGain,
  formatLength,
  formatSigned,
  formatValue,
  listNames,
  writeText,
} from "../www/util.js";

test("text is written only when it changes", () => {
  // A node that counts its writes, as a live region would announce them.
  const node = { writes: 0, text: "", get textContent() { return this.text; }, set textContent(t) { this.writes += 1; this.text = t; } };
  assert.equal(writeText(node, "Running"), true);
  assert.equal(writeText(node, "Running"), false);
  assert.equal(writeText(node, "Done"), true);
  assert.deepEqual([node.text, node.writes], ["Done", 2]);
});

test("bytes in binary units, as the solver writes them", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(1023), "1023 B");
  assert.equal(formatBytes(1536), "1.50 KiB");
  assert.equal(formatBytes(79 * 2 ** 20), "79 MiB");
  assert.equal(formatBytes(4 * 2 ** 30), "4.00 GiB");
  // GiB is the largest unit.
  assert.equal(formatBytes(2 ** 40), "1024 GiB");
});

test("a need and a limit that differ read differently, as the solver writes them", () => {
  const GiB = 2 ** 30;
  assert.deepEqual(formatBytesPair(5 * GiB, 4 * GiB), ["5.00 GiB", "4.00 GiB"]);
  assert.deepEqual(formatBytesPair(4 * GiB, 4 * GiB), ["4.00 GiB", "4.00 GiB"]);
  // 3.1 MiB over the browser's limit: both are "3.88 GiB" to two decimals.
  const limit = 4 * GiB - 128 * 2 ** 20;
  assert.equal(formatBytes(limit + 3_250_000), formatBytes(limit));
  assert.deepEqual(formatBytesPair(limit + 3_250_000, limit), ["3971.1 MiB", "3968.0 MiB"]);
  assert.deepEqual(formatBytesPair(limit + 1, limit), [`${limit + 1} B`, `${limit} B`]);
});

test("lengths in metres, kilometres from 2 km", () => {
  assert.equal(formatLength(0), "0 m");
  assert.equal(formatLength(12.25), "12.3 m");
  assert.equal(formatLength(1999), "1999 m");
  assert.equal(formatLength(2000), "2 km");
  assert.equal(formatLength(17_000), "17 km");
  assert.equal(formatLength(-3250), "-3.25 km");
});

test("colour-scale values: two digits, exponents outside 0.01 to 10⁴", () => {
  assert.equal(formatValue(0), "0");
  assert.equal(formatValue(-1), "0");
  assert.equal(formatValue(NaN), "0");
  assert.equal(formatValue(0.5), "0.50");
  assert.equal(formatValue(1234), "1.2e+3");
  assert.equal(formatValue(7.7e-4), "7.7e-4");
  assert.equal(formatValue(2e5), "2.0e+5");
});

test("signed values with a true minus sign", () => {
  assert.equal(formatSigned(0), "0");
  assert.equal(formatSigned(0.12345), "0.123");
  assert.equal(formatSigned(-250), "−250");
  assert.equal(formatSigned(-1.5e-6), "−1.50e-6");
  assert.equal(formatSigned(123_456), "1.23e+5");
});

test("gains as a factor or a fraction", () => {
  assert.equal(formatGain(1), "1");
  assert.equal(formatGain(2.5), "2.5");
  assert.equal(formatGain(0.5), "1/2");
  assert.equal(formatGain(2 ** -0.25), "1/1.19");
});

test("durations in seconds, minutes and seconds, hours and minutes, days and hours", () => {
  assert.equal(formatDuration(0.2), "1 s");
  assert.equal(formatDuration(59), "59 s");
  // Never "60 s" or "1 min 60 s": rounding carries.
  assert.equal(formatDuration(59.2), "1 min 0 s");
  assert.equal(formatDuration(60), "1 min 0 s");
  assert.equal(formatDuration(119.6), "2 min 0 s");
  assert.equal(formatDuration(125.4), "2 min 5 s");
  assert.equal(formatDuration(3599.6), "1 h 0 min");
  assert.equal(formatDuration(10800), "3 h 0 min");
  assert.equal(formatDuration(5 * 3600 + 7 * 60 + 40), "5 h 8 min");
  assert.equal(formatDuration(86_399), "1 d 0 h");
  assert.equal(formatDuration(90_000), "1 d 1 h");
  assert.equal(formatDuration(30 * 86_400), "30 d 0 h");
});

test("counts to two or three figures, with a prefix", () => {
  assert.deepEqual(
    [0, 683, 999, 1000, 6767, 9949, 9951, 33_981, 683_467, 999_400, 999_600, 1_234_567, 3e9].map(formatCount),
    ["0", "683", "999", "1.0 k", "6.8 k", "9.9 k", "10 k", "34 k", "683 k", "999 k", "1.0 M", "1.2 M", "3.0 G"],
  );
});

test("an example's name from its file", () => {
  assert.deepEqual(
    ["explosion-2d.toml", "explosion.toml", "marmousi2-central.toml", "sphere-inversion.toml", "marmousi2-50m.toml", "my_run_3d.toml"].map(exampleTitle),
    ["Explosion 2D", "Explosion", "Marmousi2 central", "Sphere inversion", "Marmousi2 50 m", "My run 3D"],
  );
});

test("an error said in a line leaves out a parse error's quote of the configuration", () => {
  const parse = "TOML parse error at line 10, column 1\n   |\n10 | durration = 0.6\n   | ^^^^^^^^^\nunknown field `durration`, expected `duration`\n";
  assert.equal(errorLine(parse), "TOML parse error at line 10, column 1: unknown field `durration`, expected `duration`");
  assert.equal(errorLine("source at [6000.0, 0.0, 300.0] is off the grid"), "source at [6000.0, 0.0, 300.0] is off the grid");
  const long = errorLine("x".repeat(400));
  assert.equal(long.length, 160);
  assert.ok(long.endsWith("…"));
});

test("a long list of names is said as its first five and how many more", () => {
  const names = Array.from({ length: 150 }, (_, i) => `part-${i}.npy`);
  assert.equal(listNames(names), "part-0.npy, part-1.npy, part-2.npy, part-3.npy, part-4.npy and 145 more");
  // Never "and 1 more": six are said whole.
  assert.equal(listNames(names.slice(0, 6)), names.slice(0, 6).join(", "));
  assert.equal(listNames(names.slice(0, 7)), `${names.slice(0, 5).join(", ")} and 2 more`);
  assert.equal(listNames(["vp.npy"]), "vp.npy");
  assert.equal(listNames([]), "");
});

test("a section's value under the pointer is read as it is drawn", () => {
  // 3 × 2 nodes: 0 1 2 / 10 11 12.
  const v = Float32Array.from([0, 1, 2, 10, 11, 12]);
  assert.equal(bilinearAt(v, 3, 2, 0, 0), 0);
  assert.equal(bilinearAt(v, 3, 2, 2, 1), 12, "the last node is reached");
  assert.equal(bilinearAt(v, 3, 2, 1.5, 0.5), (1 + 2 + 11 + 12) / 4);
  assert.equal(bilinearAt(v, 3, 2, -4, 9), 10, "clamped to the grid");
  // A grid one node high (a 2D run's plane across y) is read along its one axis.
  assert.equal(bilinearAt(Float32Array.from([0, 4]), 2, 1, 0.25, 0), 1);
  assert.equal(nearestAt(v, 3, 2, 1.4, 0.6), 11);
  assert.equal(nearestAt(v, 3, 2, 7, -1), 2);
});

test("a cache of the last few keeps the newest and those used since", () => {
  const map = new Map();
  for (const k of ["a", "b", "c"]) remember(map, k, k.toUpperCase(), 3);
  // Used again, "a" is the newest; a fourth drops the oldest, "b".
  remember(map, "a", undefined, 3);
  remember(map, "d", "D", 3);
  assert.deepEqual([...map.keys()], ["c", "a", "d"]);
  // Using one it hasn't got adds nothing.
  remember(map, "x", undefined, 3);
  assert.deepEqual([...map.keys()], ["c", "a", "d"]);
});
