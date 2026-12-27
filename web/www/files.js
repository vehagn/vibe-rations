// The model files configurations name ([model.files], relative to the configuration), by those
// names: the visitor's own, opened on the page, or else fetched from beside the examples, where
// build.sh copies the examples' own. Each is fetched once. The page and its worker each have
// one (a module is its own in each context); the page hands the worker the files the visitor
// opened (an `open` message), and remote.js puts them on the server from the page's.

/// The examples, beside this file, which name their model files relative to themselves.
const EXAMPLES = new URL("examples/", import.meta.url);

/// Where the model file `name` is fetched from: beside the examples, if it is a name relative
/// to the configuration and inside its directory (as a bundle and the run server take them:
/// no `..`, no leading `/`, no scheme), each segment percent-encoded so that nothing in one
/// (`:`, `?`, `#`, `%2e%2e`) makes another URL of it; `./` is dropped. Throws, naming it, for
/// any other: a configuration handed to a visitor reaches no other host or path through it.
export function modelUrl(name, base = EXAMPLES) {
  const segments = String(name)
    .split("/")
    .filter((s, i, all) => s !== "." || all.length === 1);
  if (/^[a-z][a-z0-9+.-]*:|\\/i.test(name) || segments.some((s) => s === "" || s === "." || s === "..")) {
    throw new Error(
      `the model file ${name} isn't named relative to the configuration, inside its directory (no .., leading / or scheme): rename it, or open it with the configuration (Open files…)`,
    );
  }
  return new URL(segments.map(encodeURIComponent).join("/"), base).href;
}

export class ModelFileCache {
  /// `base`: where names are fetched from; `get`: fetch, or a stand-in for tests.
  constructor(base = EXAMPLES, get = (url) => fetch(url)) {
    this.base = base;
    this.fetch = get;
    // The visitor's files and those fetched (promises), by name: a failure names the name
    // asked for, not another that came to the same URL first.
    this.mine = new Map();
    this.fetched = new Map();
  }

  /// The visitor's own file `name` (a Uint8Array): it takes the place of any fetched by that
  /// name.
  open(name, bytes) {
    this.mine.set(name, bytes);
  }

  /// Forgets the visitor's files: names they gave are fetched again (or found missing).
  forget() {
    this.mine.clear();
  }

  /// Whether the visitor opened a file called `name`.
  opened(name) {
    return this.mine.has(name);
  }

  /// The files the visitor opened, as [name, bytes] pairs.
  openedFiles() {
    return [...this.mine];
  }

  /// The model file `name`'s bytes: the visitor's, or fetched once (`modelUrl`: a name outside
  /// the configuration's directory throws, unfetched). A fetch that fails throws, naming the file; one that found nothing there (404) is remembered, others are tried again
  /// the next time it is asked for.
  async get(name) {
    if (this.mine.has(name)) return this.mine.get(name);
    if (!this.fetched.has(name)) {
      const url = modelUrl(name, this.base);
      const bytes = Promise.resolve()
        .then(() => this.fetch(url))
        .then(async (r) => {
          // Not beside the examples: the visitor's own, not opened yet.
          const hint = r.status === 404 ? "; open it with the configuration (Open files…)" : "";
          if (!r.ok) throw Object.assign(new Error(`${r.status} ${r.statusText}${hint}`), { status: r.status });
          return new Uint8Array(await r.arrayBuffer());
        })
        // An answer that isn't the file, or none at all (fetch's TypeError, "Failed to
        // fetch"): say which file.
        .catch((e) => {
          throw Object.assign(new Error(`fetching the model file ${name}: ${e?.message ?? e}`), { status: e?.status });
        });
      this.fetched.set(name, bytes);
      bytes.catch((e) => {
        if (e.status !== 404 && this.fetched.get(name) === bytes) this.fetched.delete(name);
      });
    }
    return this.fetched.get(name);
  }

  /// Every file `names` lists, as [name, bytes] pairs in that order (the pairs config.js's
  /// plan and bundle take), fetched one at a time (chosen while a burst of new connections
  /// could stall `vibe-rations serve`; docs/notes/server.md, "Remote runs").
  async all(names) {
    const pairs = [];
    for (const name of names) pairs.push([name, await this.get(name)]);
    return pairs;
  }
}

/// This context's files.
export const files = new ModelFileCache();
