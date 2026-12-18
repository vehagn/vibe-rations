// The configuration's editor (#editor, under the Settings tab), beyond the text itself: Copy
// link, which puts the configuration in the page's address (share.js) and copies that, and
// the configuration such an address carries, opened with the page as an example is.

import { modelFiles } from "./config.js";
import { Refused, decode, encode, KEY, payloadOf } from "./share.js";
import { $, copy, listNames, writeText } from "./util.js";

let hooks = { text: () => "", server: () => false };

/// The text the last link was copied with: the line saying so goes once the text differs.
let copied = null;

/// Binds Copy link. `text()` is the configuration being edited, `server()` whether a run
/// server served the page (a link opened there sets the run up there).
export function initEditor(h) {
  hooks = h;
  $("#share-link").addEventListener("click", (e) => copyLink(e.currentTarget));
}

/// The configuration changed (`text` as it is now): what was said of a link copied from the
/// text before goes, as the link holds that text, not this one.
export function followText(text) {
  if (copied === null || text === copied) return;
  copied = null;
  writeText($("#share-said"), "");
  $("#share-text").hidden = true;
}

/// Puts the configuration in the page's address, its hash (history.replaceState: no
/// navigation, nothing reloaded or added to the history), and copies that link, with the
/// page's way where the clipboard can't take it (util.copy: shown in #share-text, selected).
/// Says what the link does: on a page a run server serves, opened, it sets the run up there,
/// as opening any configuration does. A configuration's model files can't go in a link.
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
  if (hooks.server()) parts.push("; opened, it sets the run up on this run server, as opening any configuration does");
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
