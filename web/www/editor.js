// The configuration's editor (#editor, under the Settings tab), beyond the text itself: Copy
// link, which puts the configuration in the page's address (share.js) and copies that, the
// configuration such an address carries, opened with the page as an example is, and why the
// text doesn't read, and where, said under it, with Show to select the place.

import { configError, modelFiles, placed } from "./config.js";
import { Refused, decode, encode, KEY, payloadOf } from "./share.js";
import { $, copy, listNames, writeText } from "./util.js";

let hooks = { text: () => "", server: () => false };

/// The text the last link was copied with: the line saying so goes once the text differs.
let copied = null;

/// How long typing rests before the editor says why its text doesn't read: a polite status
/// is still heard each time it changes, and pauses of a few hundred milliseconds come
/// between a typist's words, where a text half-typed doesn't read; a second is a pause of
/// someone who has stopped. A text that reads clears the line at once.
const REST = 1000;

/// When a key last changed the text (an input event), and the reason waiting for the rest.
let typedAt = -Infinity;
let waiting;

/// Binds Copy link and Show. `text()` is the configuration being edited, `server()` whether
/// a run server served the page (a link opened there sets the run up there once applied).
export function initEditor(h) {
  hooks = h;
  $("#share-link").addEventListener("click", (e) => copyLink(e.currentTarget));
  $("#editor").addEventListener("input", () => (typedAt = performance.now()));
  $("#editor-show").addEventListener("click", showPlace);
}

/// The configuration changed (`text` as it is now): what was said of a link copied from the
/// text before goes, as the link holds that text, not this one, and the line under the
/// editor says why the text doesn't read, if it doesn't.
export function followText(text) {
  checkText(text);
  if (copied === null || text === copied) return;
  copied = null;
  writeText($("#share-said"), "");
  $("#share-text").hidden = true;
}

/// Says under the editor why `text` doesn't read, and where (settings/form.rs's config_error), once
/// typing has rested (REST; at once for a text put there whole: an example, a file, a form's
/// edit), or clears it as soon as the text reads. Never touches the selection: the caret
/// stays where the visitor types, and only Show moves it. Nothing for an empty editor, which
/// the form above already asks to be filled.
function checkText(text) {
  clearTimeout(waiting);
  const why = configError(text);
  const wait = typedAt + REST - performance.now();
  if (!why || wait <= 0) return sayWhy(why);
  // Said only if the text is still this one: a key since has its own check coming.
  waiting = setTimeout(() => hooks.text() === text && sayWhy(why), wait);
}

/// Writes the line under the editor (or empties it), marks the editor invalid while it says
/// something, and offers Show where the reason has a place.
function sayWhy(why) {
  writeText($("#editor-error"), why ? placed(why) : "");
  $("#editor-show").hidden = why?.from == null;
  if (why) $("#editor").setAttribute("aria-invalid", "true");
  else $("#editor").removeAttribute("aria-invalid");
}

/// Show: selects the place the line names in the editor, found again in the text as it is
/// now (a key may have changed it since the line was written), with the focus, as a
/// selection is made to be acted on. The focus goes to the editor even where there is no
/// longer a place, as Show is hidden then.
function showPlace() {
  const editor = $("#editor");
  clearTimeout(waiting);
  const why = configError(editor.value);
  sayWhy(why);
  editor.focus();
  if (why?.from == null) return;
  editor.setSelectionRange(why.from, why.to);
  // A selection set from a script isn't scrolled to (Chromium leaves the textarea as it
  // was), so the place is brought to the middle of the editor here.
  const middle = (editor.clientHeight - (parseFloat(getComputedStyle(editor).lineHeight) || 0)) / 2;
  editor.scrollTop = Math.max(0, depthOf(editor, why.from) - middle);
}

/// How far down `editor`'s content the place `at` (an offset in UTF-16 code units) lies, in
/// pixels: measured on a hidden copy of the text up to it, wrapped as the editor wraps its
/// lines, as a long line wraps on a phone and a line's number alone doesn't say where it is.
function depthOf(editor, at) {
  const style = getComputedStyle(editor);
  const copy = document.createElement("div");
  const wrapping = ["whiteSpace", "overflowWrap", "wordBreak", "tabSize", "letterSpacing", "wordSpacing"];
  for (const p of ["fontFamily", "fontSize", "fontWeight", "fontStyle", "lineHeight", ...wrapping, "paddingTop", "paddingRight", "paddingLeft"]) {
    copy.style[p] = style[p];
  }
  // The editor's width inside its borders, less a scroll bar's: the width its lines wrap in.
  Object.assign(copy.style, { position: "absolute", top: "0", left: "0", visibility: "hidden", boxSizing: "border-box", width: `${editor.clientWidth}px` });
  copy.textContent = editor.value.slice(0, at);
  const mark = copy.appendChild(document.createElement("span"));
  mark.textContent = "\u200b"; // a line of its own after a final break
  document.body.append(copy);
  const depth = mark.offsetTop;
  copy.remove();
  return depth;
}

/// Puts the configuration in the page's address, its hash (history.replaceState: no
/// navigation, nothing reloaded or added to the history), and copies that link, with the
/// page's way where the clipboard can't take it (util.copy: shown in #share-text, selected).
/// Says what the link does: on a page a run server serves, opened, it is planned on the page and
/// Run sets its run up there (app.js's openShared; one the page can't plan waits for Apply,
/// which sets it up there to show it). A configuration's model files can't go in a link.
async function copyLink(button) {
  const text = hooks.text();
  const said = $("#share-said");
  if (!text.trim()) return void writeText(said, "No link: there is no configuration to put in one.");
  let payload;
  try {
    payload = await encode(text);
  } catch (e) {
    return void writeText(said, `No link: ${e instanceof Refused ? e.message : (e.message ?? e)}.`);
  }
  const url = new URL(location.href);
  url.hash = `${KEY}=${payload}`;
  history.replaceState(history.state, "", url);
  const done = await copy(url.href, button, $("#share-text"));
  copied = text;
  const parts = [
    done ? "Copied a link that opens this configuration as it is now" : "The link below, selected, opens this configuration as it is now: copy it",
  ];
  if (hooks.server()) parts.push("; opened on this run server, Run sets it up there");
  parts.push(".");
  const files = modelFiles(text);
  if (files.length) parts.push(` A link can't carry the model files it names: whoever opens it opens ${listNames(files)} with Open files….`);
  writeText(said, parts.join(""));
}

/// The configuration the page's address carries (`#config=…`): {text}, {error} saying in
/// words why it can't be opened, or null for an address that carries none.
export async function linked() {
  const payload = payloadOf(location.hash);
  if (payload === null) return null;
  try {
    return { text: await decode(payload) };
  } catch (e) {
    // A browser without DecompressionStream("deflate-raw") can't read one either.
    return { error: e instanceof Refused ? e.message : `it can't be read here (${e.message ?? e})` };
  }
}

/// Takes a configuration out of the page's address, once another takes its place: reloaded,
/// the page shows what its list says, not the link's.
export function forgetLink() {
  if (payloadOf(location.hash) === null) return;
  history.replaceState(history.state, "", `${location.pathname}${location.search}`);
}
