# tiny_http 0.12.0, vendored

The HTTP server under `vibe-rations serve`, kept here with three fixes (below; AGENTS.md,
Notes, "Remote runs"): its connection pool loses no wake-up, a body left unread is no
longer drained into one buffer as long as the client declared, and a body sent in chunks
and left unread is read to its end as one with a length is. The root `Cargo.toml` takes
it in place of crates.io's through `[patch.crates-io]`, and leaves it out of the
workspace (`workspace.exclude`), so `cargo test --workspace`, clippy and `cargo fmt` pass
it by; `just lint` fails if `Cargo.lock` takes tiny_http from a registry, which a `[patch]`
that no longer matches the version asked for would do with only a warning. A newer
tiny_http replaces this one only with the three fixes carried over, or with the
`tests/remote.rs` tests that hold them, `a_burst_of_new_connections_is_answered_at_once`,
`a_body_declared_huge_and_never_read_aborts_nothing` and
`a_body_in_chunks_and_never_read_resets_nothing`, passing without them.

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
- **`src/util/equal_reader.rs`, `EqualReader`'s `Drop`: what is left of a body is read
  through a buffer of 4 KiB, where upstream allocated a buffer as long as what was left
  for each read.** As it drops a request, tiny_http reads and throws away what the handler
  left of its body (over 1 KiB; it reads a smaller one before handing the request on), so
  that the connection's next request starts where the body ends; what is left is the
  client's `Content-Length` less what was read, any number it likes. One request declaring
  more than the machine could map, to any path that `serve` answers without reading the
  body (an upload to a run gone meanwhile, a refusal), aborted the server (SIGABRT), and
  every run's wavefield with it: 2^62 bytes on any machine, 1 TiB on one with less memory
  and swap than that, under Linux's default overcommit. The same bytes are read, no
  further. Upstream has the change as pull requests #290 (closed unmerged) and #294 (open),
  and tiny_http_dh 0.12.4 carries it.
- **`src/request.rs`, `ReadOut` around the decoder of a body sent in chunks: as a request
  is dropped, what its handler left of such a body is read to its end and thrown away,
  4 KiB at a time, where upstream left it in the connection.** A body with a length was
  always read out (above); one in chunks never was, so a request with a
  `Transfer-Encoding` answered before its body was read (an upload, which `serve` refuses
  with 411 for saying no length; any refusal) went wrong either way. On a connection kept
  open, the next request was read from the middle of that body: a 400, and the connection
  closed. On one that closes (`Connection: close`), it closed on what was unread, or under
  a client still sending, and Linux resets a connection closed so (a close with data
  unread, or data that reaches a socket already closed). The client's sending then fails
  (`EPIPE`; `ENOTCONN` from a half-close), and a reset can cost it the response that was
  sent (RFC 9112, 9.6). Python's `http.client`, which sends a whole body before it reads
  anything, got a broken pipe in 39 of 40 uploads in chunks (1 and 16 MiB) and the 411
  with its reason in one, and the 411 in 40 of 40 since; curl 8.5, which reads while it
  sends and stops at the answer, was told the reason either way. The reading ends at the
  body's last chunk, where the connection ends, or at the first error (a chunk's size
  that isn't one), and nothing is read after that: past its end the decoder would take
  the connection's next request for a chunk. Two things come with it, both as for a body
  with a length. The client decides how long the reading takes: a body never finished
  holds its request's thread until the connection closes. And the body announced is read
  whether or not its client was told to send it, one of the two things RFC 9110 (10.1.1)
  has a server do that answers before the content came (the other is to close): a client
  that asked `Expect: 100-continue`, was answered without one, and then neither sends
  its body nor closes the connection has its next request read as that body. With a
  length that request waits unanswered, as it always did; in chunks it is answered 400,
  where it was answered before this change. curl 8.5 closes the connection there.
- `Cargo.toml` ends with `[lints.rust] warnings = "allow"`: cargo silences a crates.io
  dependency's warnings but not a path's, and 0.12.0 has two (an unused import, an unused
  trait) that every build would print.

Nothing else. To check, unpack the `.crate`
(`https://crates.io/api/v1/crates/tiny_http/0.12.0/download`) and `diff -r` it against this
directory.

## Not carried over: the fork's fixes for CVE-2026-66752 and CVE-2026-66753

Both CVEs (VulnCheck, 2026-07-28) name tiny_http through 0.12.0. No release of tiny_http
fixes them. On 2026-12-10 GitHub's advisory database had them unreviewed and with no package
named (GHSA-5hc2-r3jq-vc45, GHSA-5wm6-g4fr-88x8), and RustSec not at all, so `cargo audit`
doesn't report them. tiny_http_dh 0.12.4 says it fixes both, and its code does this:

- **66752, request smuggling.** 0.12.0 decodes a body as chunked whenever a request has a
  `Transfer-Encoding`, whatever it says, and then ignores its `Content-Length`. The fork
  answers 400 and closes the connection unless the first `Transfer-Encoding` line is
  `chunked` alone, and when a `Content-Length` comes beside it (`request.rs`, `client.rs`).
- **66753, CR and LF in headers.** 0.12.0 takes any ASCII byte into a header's name or
  value, a request's (a bare LF stays in the value) or one an application builds. The fork
  refuses every control byte there (`common.rs`): a request with one is answered 400, and
  `Header::from_bytes` fails.

Neither reaches `serve` as it is used, and neither fix is clean, so neither is carried
over (both were tried on a `serve` built with them, with raw requests like the one below):

- 66752 is a disagreement with a second reader of the same bytes, a proxy in front that
  frames a request by the other header. `serve` has none: SSH's forwarding and the
  container's published port pass each connection's bytes on unread, and a browser can set
  neither header. Against `serve` alone it does what the CVE says (below: one request by
  its `Content-Length`, whose body ends in a second, is answered twice), but a client that
  smuggles a request past nobody sends what it could have sent anyway; and a body not
  chunked under `Transfer-Encoding` holds its thread until the client closes, as a body
  declared and never sent does. The fork checks only the first `Transfer-Encoding` line
  and leaves `Content-Length` as it was (`35, 35` reads as no length, so no body, and of
  two that differ the first counts: either is answered twice with its fix too), so it
  would not make a proxy in front safe either.
- 66753's response side needs an application that puts what a request sent into a
  response header. `serve` puts none there (its headers are constants, numbers and its own
  ETags), and tiny_http takes none from the request. The request side matters to a proxy
  that passes the header on to a server that ends lines at a bare LF, and `serve` passes
  nothing on. The fork also refuses a tab inside a value, which HTTP allows (RFC 9110,
  5.5): a request with one is answered 400.

Put an HTTP proxy in front of `serve` (to add authentication, say) and 66752 applies: first
make tiny_http frame a request one way only, the strict reading of RFC 9112, 6.3
(`Transfer-Encoding: chunked` alone and no `Content-Length`, or one `Content-Length` of
digits; anything else refused and the connection closed), with a test of each case. To see
it, against a `serve` on port 8088:

    printf 'GET /api/info HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: identity\r\nContent-Length: 48\r\n\r\n0\r\n\r\nGET /api/runs HTTP/1.1\r\nHost: localhost\r\n\r\n' | nc -w 3 localhost 8088

answers twice (200 and 200), where a proxy reading the `Content-Length` sent one request;
without the `Transfer-Encoding` line, once. The `0\r\n\r\n` is the body's end as tiny_http
reads it, in chunks. Until a body in chunks left unread was read out (above), the second
request needed none before it (with `Content-Length: 43`: 200 and 200 then; 200 and 400
now, the second request's first line read as a chunk's size and the rest of it refused).
The requests name `localhost`, since `serve` refuses any other name with a 403 (AGENTS.md,
Notes, "Remote runs").
