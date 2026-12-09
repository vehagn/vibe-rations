# tiny_http 0.12.0, vendored

The HTTP server under `vibe-rations serve`, kept here with its connection pool fixed
(below; AGENTS.md, Notes, "Remote runs"). The root `Cargo.toml` takes it in place of
crates.io's through `[patch.crates-io]`, and leaves it out of the workspace
(`workspace.exclude`), so `cargo test --workspace`, clippy and `cargo fmt` pass it by;
`just lint` fails if `Cargo.lock` takes tiny_http from a registry, which a `[patch]` that no
longer matches the version asked for would do with only a warning. A newer tiny_http
replaces this one only with the fix carried over, or with
`tests/remote.rs`'s `a_burst_of_new_connections_is_answered_at_once` passing without it.

## Where it is from

The crate as published on crates.io, version 0.12.0 (upstream commit `212b1c4`), whose
`.crate` has the SHA-256 `389915df6413a2e74fb181895f933386023c71110878cd0825588928e64cdc82`
that `Cargo.lock` held for it. It is MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).

Kept: `src/`, `Cargo.toml` (cargo's normalised manifest), `README.md`, `CHANGELOG.md` and the
licences. Left out, since nothing here builds them: `tests/`, `benches/`, `examples/` (which
hold a TLS key pair), `Cargo.toml.orig`, `Cargo.lock`, `.github/`, `.gitattributes`,
`.gitignore`, `.cargo_vcs_info.json`.

## What differs from the published crate

- **`src/util/task_pool.rs`, `TaskPool::spawn`: a new thread when
  `waiting_tasks <= queue.len()`, where upstream has `waiting_tasks == 0`.** The pool runs
  each connection on a thread for as long as it stays open and wakes an idle thread for each
  new one, but counts a thread woken and not yet run as idle. Every task in the queue was
  sent a wake-up, and a woken thread stops counting only as it takes a task, so only the
  threads counted beyond the queue's length are free. Upstream queued a connection whenever
  the count was above 0, so one that came while woken threads hadn't run yet got a wake-up
  that reached nobody, and waited until another connection closed: a browser's burst of new
  connections to a fresh server stalled a file of the page for as long as the browser kept
  its other connections open. tiny_http_dh 0.12.4, a fork, makes the same change among
  others (a cap on threads, a queue that refuses connections past its length).
- `Cargo.toml` ends with `[lints.rust] warnings = "allow"`: cargo silences a crates.io
  dependency's warnings but not a path's, and 0.12.0 has two (an unused import, an unused
  trait) that every build would print.

Nothing else. To check, unpack the `.crate`
(`https://crates.io/api/v1/crates/tiny_http/0.12.0/download`) and `diff -r` it against this
directory.
