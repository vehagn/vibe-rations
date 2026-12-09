# tiny_http 0.12.0, vendored

The HTTP server under `vibe-rations serve`, kept here so that its connection pool can be
fixed (AGENTS.md, Notes, "Remote runs"). The root `Cargo.toml` takes it in place of
crates.io's through `[patch.crates-io]`, and leaves it out of the workspace
(`workspace.exclude`), so `cargo test --workspace`, clippy and `cargo fmt` pass it by;
`just lint` fails if `Cargo.lock` takes tiny_http from a registry, which a `[patch]` that no
longer matches the version asked for would do with only a warning.

## Where it is from

The crate as published on crates.io, version 0.12.0 (upstream commit `212b1c4`), whose
`.crate` has the SHA-256 `389915df6413a2e74fb181895f933386023c71110878cd0825588928e64cdc82`
that `Cargo.lock` held for it. It is MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).

Kept: `src/`, `Cargo.toml` (cargo's normalised manifest), `README.md`, `CHANGELOG.md` and the
licences. Left out, since nothing here builds them: `tests/`, `benches/`, `examples/` (which
hold a TLS key pair), `Cargo.toml.orig`, `Cargo.lock`, `.github/`, `.gitattributes`,
`.gitignore`, `.cargo_vcs_info.json`.

## What differs from the published crate

- `Cargo.toml` ends with `[lints.rust] warnings = "allow"`: cargo silences a crates.io
  dependency's warnings but not a path's, and 0.12.0 has two (an unused import, an unused
  trait) that every build would print.

Nothing else. To check, unpack the `.crate`
(`https://crates.io/api/v1/crates/tiny_http/0.12.0/download`) and `diff -r` it against this
directory.
