# tiny_http 0.12.4, vendored

The HTTP server under `vibe-rations serve`, kept here with one fix (below; AGENTS.md, Notes,
"Remote runs"): a body sent in chunks and left unread is read to its end, however long, as
one with a length is. The root `Cargo.toml` takes it in place of crates.io's through
`[patch.crates-io]`, and leaves it out of the workspace (`workspace.exclude`), so `cargo test
--workspace`, clippy and `cargo fmt` pass it by; `just lint` fails if `Cargo.lock` takes
tiny_http from a registry, which a `[patch]` that no longer matches the version asked for
would do with only a warning, and Renovate waits for approval on its releases
(`renovate.json5`). A newer tiny_http replaces this one only with the fix carried over, or
with the `tests/remote.rs` tests of the server's connections passing without it
(`a_burst_of_new_connections_is_answered_at_once`,
`a_body_declared_huge_and_never_read_aborts_nothing`,
`a_body_in_chunks_and_never_read_resets_nothing`, `a_request_framed_two_ways_is_answered_once`).

## Where it is from

The crate as published on crates.io, version 0.12.4 (2027-01-02), whose `.crate` has the
SHA-256 `43984401e1b794837b9259a01c421ab24dfc3b82dddd90f12909c64773e2bdef`. It is MIT OR
Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).

Kept: `src/`, `Cargo.toml` (cargo's normalised manifest), `README.md`, `CHANGELOG.md` and the
licences. Left out, since nothing here builds them: `tests/`, `benches/`, `examples/` (which
hold a TLS key pair), `Cargo.toml.orig`, `Cargo.lock`, `.github/`, `.gitattributes`,
`.gitignore`, `.cargo_vcs_info.json`. The manifest still names the tests, benches and
examples; cargo looks for their files only to build them, which nothing here does.

## What differs from the published crate

- **`src/request.rs`, `CHUNKED_BODY_SKIP_LIMIT`: `usize::MAX`, where upstream has 256 KiB.**
  As it drops a request, tiny_http reads and throws away what the handler left of a body
  sent in chunks (`ChunkedBody`'s `Drop`, new in 0.12.3), so that the connection's next
  request starts where the body ends. Past the limit it stops, and closes the connection
  after the answer instead, so that a client can't hold the thread. A request with a
  `Transfer-Encoding` answered before its body was read (an upload, which `serve` refuses
  with 411 for saying no length; any refusal) then closes on a body still being sent, and
  Linux resets a connection closed so: the client's sending fails (`EPIPE`; `ENOTCONN` from
  a half-close), and a reset can cost it the answer that was sent (RFC 9112, 9.6).
  `a_body_in_chunks_and_never_read_resets_nothing`, whose client hears the 411 first and
  then sends 16 MiB, broke after 5 chunks of 64 KiB with upstream's limit; Python's
  `http.client`, which sends a whole body before it reads anything, got a broken pipe in 39
  of 40 uploads in chunks (1 and 16 MiB) with 0.12.0, which never read such a body out.
  Without the limit a body in chunks is read as one with a length always was, whatever its
  length (`EqualReader`'s `Drop`), and the client decides how long that takes: a body never
  finished holds its request's thread until the connection closes. `serve` listens on
  localhost alone, reached through SSH, so the clients that could hold a thread are the
  user's own. Upstream's other guard stays: a body never read after `Expect: 100-continue`
  closes the connection rather than wait for a body the client was never asked for.
- `Cargo.toml` ends with `[lints.rust] warnings = "allow"`: cargo silences a crates.io
  dependency's warnings but not a path's, and 0.12.4 has two (an unused import, an unused
  trait) that every build would print.

Nothing else. To check, unpack the `.crate`
(`https://crates.io/api/v1/crates/tiny_http/0.12.4/download`) and `diff -r` it against this
directory.

## What 0.12.1 to 0.12.4 brought, in place of fixes of ours

Until 2027-01-02 this directory held 0.12.0 with three fixes, and two CVEs not fixed
(the history of this file says why). Upstream released 0.12.1 to 0.12.4 from 2026-12-28, and
they carry all of it:

- **The pool's lost wake-up** (0.12.1, upstream's #291): `TaskPool::spawn` starts a thread
  when `waiting_tasks <= queue.len()`, the line this directory carried
  (`a_burst_of_new_connections_is_answered_at_once`).
- **A body declared huge and never read** (0.12.1, #294): what is left of it is read
  through a fixed buffer, 8 KiB here where ours was 4 KiB, not one as long as the client
  declared (`a_body_declared_huge_and_never_read_aborts_nothing`).
- **A body in chunks left unread** (0.12.3, #312): read out as the request is dropped, up to
  the limit above; an error decoding it closes the connection after the answer.
- **CVE-2026-66752, request smuggling** (0.12.2, #300): a request whose body's end is
  ambiguous is answered 400 and its connection closed: a `Transfer-Encoding` whose last
  coding isn't `chunked`, one beside a `Content-Length`, one in HTTP/1.0, a `Content-Length`
  that isn't digits, several that differ. 0.12.0 read any `Transfer-Encoding` as chunked and
  ignored the length, so a proxy in front framing by the length saw one request where
  `serve` answered two (`a_request_framed_two_ways_is_answered_once`). This is the strict
  framing the old notes asked for before a proxy is put in front of `serve`. A `Content-Length`
  that isn't one is now tiny_http's 400, where it was `serve`'s 411
  (`an_upload_says_how_long_it_is`).
- **CVE-2026-66753, CR and LF in headers** (0.12.2, #299): a request line or header line
  with a bare CR or LF is answered 400, and `Header::from_bytes` refuses a control byte
  other than a tab in a value (HTTP allows the tab, RFC 9110, 5.5). `serve` put no request
  data into a response header before either.

0.12.1 also made `log` a default feature (`serve` takes the defaults) and `Response`
`#[must_use]`; 0.12.4 ignores a `NaN` weight in a `TE` header, which made `respond` panic.
