// The model files configurations name ([model.files], relative to the configuration), by those
// names: the visitor's own, opened on the page, or else fetched from beside the examples, where
// build.sh copies the examples' own. Each is fetched once. The page and its worker each have
// one (a module is its own in each context); the page hands the worker the files the visitor
// opened (an `open` message), and remote.js puts them on the server from the page's.

/// The examples, beside this file, which name their model files relative to themselves.
const EXAMPLES = new URL("examples/", import.meta.url);

export class ModelFileCache {
  /// `base`: where names are fetched from; `get`: fetch, or a stand-in for tests.
  constructor(base = EXAMPLES, get = (url) => fetch(url)) {
    this.base = base;
    this.fetch = get;
    // The visitor's files, by name, and those fetched (promises), by URL.
    this.mine = new Map();
    this.fetched = new Map();
  }

  /// The visitor's own file `name` (a Uint8Array): it takes the place of any fetched by that
  /// name.
  open(name, bytes) {
    this.mine.set(name, bytes);
  }

  /// Whether the visitor opened a file called `name`.
  opened(name) {
    return this.mine.has(name);
  }

  /// The files the visitor opened, as [name, bytes] pairs.
  openedFiles() {
    return [...this.mine];
  }

  /// The model file `name`'s bytes: the visitor's, or fetched once. A fetch that fails throws,
  /// naming the file; one that found nothing there (404) is remembered, others are tried again
  /// the next time it is asked for.
  async get(name) {
    if (this.mine.has(name)) return this.mine.get(name);
    const url = new URL(name, this.base).href;
    if (!this.fetched.has(url)) {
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
      this.fetched.set(url, bytes);
      bytes.catch((e) => {
        if (e.status !== 404 && this.fetched.get(url) === bytes) this.fetched.delete(url);
      });
    }
    return this.fetched.get(url);
  }

  /// Every file `names` lists, as [name, bytes] pairs in that order (the pairs config.js's
  /// plan and bundle take), fetched one at a time: a burst of new connections can stall
  /// `vibe-rations serve` (AGENTS.md, "Remote runs").
  async all(names) {
    const pairs = [];
    for (const name of names) pairs.push([name, await this.get(name)]);
    return pairs;
  }
}

/// This context's files.
export const files = new ModelFileCache();
