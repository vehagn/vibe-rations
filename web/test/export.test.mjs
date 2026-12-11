// The exported picture's text (web/www/export.js): captions and titles wrapped between words
// to the width they have, as the page's HTML wraps them.

import { test } from "node:test";
import assert from "node:assert/strict";
import { wrap } from "../www/export.js";

/// A context whose every character is 7 pixels wide.
const ctx = { measureText: (text) => ({ width: 7 * text.length }) };

test("wraps between words, as many to a line as fit", () => {
  assert.deepEqual(wrap(ctx, "vz: red moves down (+z), blue up", 7 * 14), ["vz: red moves", "down (+z),", "blue up"]);
  assert.deepEqual(wrap(ctx, "one line", 1000), ["one line"]);
});

test("a word wider than the line has a line of its own, and nothing is no lines", () => {
  assert.deepEqual(wrap(ctx, "a particularly long word", 7 * 5), ["a", "particularly", "long", "word"]);
  assert.deepEqual(wrap(ctx, "  ", 100), []);
  assert.deepEqual(wrap(ctx, undefined, 100), []);
});
