// Small helpers the page's modules share: finding elements, making them, formatting numbers.

export const $ = (selector) => document.querySelector(selector);

/// An element with properties (and dataset entries under `data`) and children.
export function el(tag, props = {}, children = []) {
  const { data, ...rest } = props;
  const e = Object.assign(document.createElement(tag), rest);
  if (data) Object.assign(e.dataset, data);
  e.append(...children);
  return e;
}

/// Sets a node's text, unless it already reads so; whether it changed. For live regions
/// (role="status"): some screen readers announce text written again, even unchanged.
export function writeText(node, text) {
  if (node.textContent === text) return false;
  node.textContent = text;
  return true;
}

/// Bytes for people, as the solver writes them: B, KiB, MiB or GiB.
export function formatBytes(bytes) {
  const units = ["B", "KiB", "MiB", "GiB"];
  let v = bytes;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u += 1;
  }
  return u === 0 ? `${bytes} B` : `${v < 10 ? v.toFixed(2) : v.toFixed(0)} ${units[u]}`;
}

/// Two amounts of bytes, a need and what there is for it, as formatBytes writes them, unless
/// that writes them alike though they differ: then in MiB to a tenth, or in bytes. As the
/// solver's `memory::human_pair`.
export function formatBytesPair(a, b) {
  const pair = [formatBytes(a), formatBytes(b)];
  if (pair[0] !== pair[1] || a === b) return pair;
  const mib = (v) => `${(v / 2 ** 20).toFixed(1)} MiB`;
  if (mib(a) !== mib(b)) return [mib(a), mib(b)];
  return [`${a} B`, `${b} B`];
}

/// A count for people, to two or three figures: 683, 6.8 k, 34 k, 1.2 M.
export function formatCount(n) {
  const scales = [
    [1e9, "G"],
    [1e6, "M"],
    [1e3, "k"],
  ];
  for (const [i, [scale, prefix]] of scales.entries()) {
    if (n < scale * 0.9995) continue;
    const v = n / scale;
    const text = v < 9.95 ? v.toFixed(1) : String(Math.round(v));
    // Rounded up to a thousand: the next prefix says it better.
    if (text === "1000" && i > 0) return `1.0 ${scales[i - 1][1]}`;
    return `${text} ${prefix}`;
  }
  return String(n);
}

/// An example's name from its file, as the list of examples shows it: "explosion-2d.toml" is
/// "Explosion 2D", "marmousi2-central.toml" "Marmousi2 central", "marmousi2-50m.toml"
/// "Marmousi2 50 m".
export function exampleTitle(file) {
  const words = file.replace(/\.toml$/, "").split(/[-_]+/).filter(Boolean);
  const word = (w, i) =>
    /^[23]d$/i.test(w) ? w.toUpperCase() : /^\d+m$/.test(w) ? `${w.slice(0, -1)} m` : i === 0 ? w[0].toUpperCase() + w.slice(1) : w;
  return words.map(word).join(" ");
}

export function formatLength(m) {
  return Math.abs(m) >= 2000 ? `${+(m / 1000).toFixed(2)} km` : `${+m.toFixed(1)} m`;
}

/// Puts `value` in `map` under `key` as its newest entry, or makes the entry there the newest
/// (`value` undefined), and drops the oldest past `limit`: a cache of the last few used.
export function remember(map, key, value, limit) {
  const kept = value === undefined ? map.get(key) : value;
  if (kept === undefined) return;
  map.delete(key);
  map.set(key, kept);
  for (const old of map.keys()) {
    if (map.size <= limit) break;
    map.delete(old);
  }
}

/// The value of a row-major `width` × `height` grid at (x, y) in nodes, fractional, bilinear
/// between the four nodes around it as the section is drawn (field-view.js), clamped to the
/// grid; an axis one node long is not interpolated.
export function bilinearAt(values, width, height, x, y) {
  const corner = (p, n) => Math.min(Math.max(Math.floor(p), 0), Math.max(n - 2, 0));
  x = Math.min(Math.max(x, 0), width - 1);
  y = Math.min(Math.max(y, 0), height - 1);
  const [i, j] = [corner(x, width), corner(y, height)];
  const [i1, j1] = [Math.min(i + 1, width - 1), Math.min(j + 1, height - 1)];
  const [fx, fy] = [x - i, y - j];
  const at = (a, b) => values[b * width + a];
  const top = at(i, j) * (1 - fx) + at(i1, j) * fx;
  const bottom = at(i, j1) * (1 - fx) + at(i1, j1) * fx;
  return top * (1 - fy) + bottom * fy;
}

/// The value of the node nearest (x, y) in a row-major `width` × `height` grid.
export function nearestAt(values, width, height, x, y) {
  const i = Math.min(Math.max(Math.round(x), 0), width - 1);
  const j = Math.min(Math.max(Math.round(y), 0), height - 1);
  return values[j * width + i];
}

export function formatValue(v) {
  if (!(v > 0)) return "0";
  return v >= 0.01 && v < 1e4 ? v.toPrecision(2) : v.toExponential(1);
}

/// A signed or unsigned value with three significant digits, for colour scales.
export function formatSigned(v) {
  if (v === 0) return "0";
  const a = Math.abs(v);
  const s = a >= 0.01 && a < 1e5 ? String(+a.toPrecision(3)) : a.toExponential(2);
  return v < 0 ? `−${s}` : s;
}

export function formatGain(g) {
  return g >= 1 ? String(+g.toFixed(2)) : `1/${+(1 / g).toFixed(2)}`;
}

/// A time left, to the second under a minute (rounded up), then in minutes and seconds,
/// hours and minutes, or days and hours.
export function formatDuration(s) {
  const t = s < 60 ? Math.ceil(s) : Math.round(s);
  if (t < 60) return `${t} s`;
  if (t < 3600) return `${Math.floor(t / 60)} min ${t % 60} s`;
  const m = Math.round(t / 60);
  if (m < 24 * 60) return `${Math.floor(m / 60)} h ${m % 60} min`;
  const h = Math.round(t / 3600);
  return `${Math.floor(h / 24)} d ${h % 24} h`;
}

export function download(blob, name) {
  const a = el("a", { href: URL.createObjectURL(blob), download: name });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

/// Fills a <details> memory box from a memory estimate: the total in its summary, the parts
/// in its list. `limit` and `where` say what it is measured against. With an `error` (the
/// configuration can't be planned) the summary says so, and the box holds the whole message.
export function showMemory(box, memory, error, { what = "Memory" } = {}) {
  box.hidden = false;
  box.dataset.error = Boolean(error);
  const [list, why] = [box.querySelector("dl"), box.querySelector(".why")];
  list.hidden = Boolean(error);
  why.hidden = !error;
  if (error) {
    box.dataset.over = false;
    box.querySelector("summary").textContent = `${what}: not known, ${errorLine(error)}`;
    why.textContent = error;
    return;
  }
  const server = memory.where === "server";
  const [peak, limit] = memory.limit == null ? [formatBytes(memory.peak), null] : formatBytesPair(memory.peak, memory.limit);
  const over = memory.limit != null && memory.peak > memory.limit;
  box.dataset.over = over;
  box.querySelector("summary").textContent = over
    ? server
      ? `${what}: ${peak}, more than the server has available (${limit})`
      : `${what}: ${peak}, more than a browser can give (${limit})`
    : server
      ? `${what}: ${peak}` + (limit ? ` of the server's ${limit} available` : " on the server")
      : `${what}: ${peak} of the browser's ${limit}`;
  list.replaceChildren(
    ...memory.parts.flatMap(({ what, bytes, transient }) => [
      el("dt", { textContent: formatBytes(bytes) }),
      el("dd", { textContent: transient ? `${what} (only then)` : what }),
    ]),
  );
}

/// An error on one line, to say in a few words: without a parse error's quote of the
/// configuration ("10 | durration = 0.3" and the caret under it), its lines joined, and cut
/// short past `max` characters.
export function errorLine(message, max = 160) {
  const line = String(message)
    .split("\n")
    .filter((l) => l.trim() && !/^\s*\d*\s*\|/.test(l))
    .map((l) => l.trim())
    .join(": ")
    .replace(/:+\s*:/g, ":");
  return line.length > max ? `${line.slice(0, max - 1).trimEnd()}…` : line;
}

/// Names said in a line: the first `shown` of them, then how many more ("a.npy, b.npy and 145
/// more"), so that a long list of files opened stays a line.
export function listNames(names, shown = 5) {
  if (names.length <= shown + 1) return names.join(", ");
  return `${names.slice(0, shown).join(", ")} and ${names.length - shown} more`;
}

/// Copies `text` to the clipboard, saying so on `button` for a moment. Where the page may not
/// write the clipboard (an origin that isn't secure has no navigator.clipboard), `shown` is
/// selected and copied the old way (execCommand), or left selected for the visitor to copy:
/// an element showing the text, or a textarea to show it in. Whether it was copied.
export async function copy(text, button, shown) {
  try {
    await navigator.clipboard.writeText(text);
    flash(button, "Copied");
    return true;
  } catch {} // no clipboard here, or no leave to write it
  if (shown.tagName === "TEXTAREA") {
    shown.value = text;
    shown.hidden = false;
    shown.focus();
    shown.select();
  } else {
    const range = document.createRange();
    range.selectNodeContents(shown);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
  }
  let copied = false;
  try {
    copied = document.execCommand("copy");
  } catch {}
  flash(button, copied ? "Copied" : "Selected: copy it");
  return copied;
}

function flash(button, text) {
  const before = button.textContent;
  button.textContent = text;
  setTimeout(() => (button.textContent = before), 1200);
}
