---
name: remote-runs
description: Run vibe-rations simulations on another machine - `vibe-rations serve` there, `run --remote`/`remote` on the command line, the web page served by the server. Use when starting, following, debugging or changing remote runs, the run server's HTTP API (src/server.rs), its client (src/remote.rs), web/www/remote.js, or the solver image (Containerfile, publish.yaml).
---

# Remote runs

`vibe-rations serve` keeps simulations for clients that come and go: the command line
(`run --remote`, `remote`) and the web page (`web/www/remote.js`). It listens on localhost,
and SSH tunnels reach it. The README's "Remote runs" has the user's view; this is for working
on it.

The maintainer's simulation machine is `gauss` (`ssh gauss`; 6-core Xeon, 62 GiB, Debian 13):
the server runs there, its runs in `/srv/data/runs`, and a clone with its dev container in
`/srv/data/vibe-rations` runs the studies (`ssh gauss 'cd /srv/data/vibe-rations && just in
<recipe>'`). `deploy/simulation-host/` has its setup script and the record of what it got;
add to that record whatever you install there.

## Try it locally

```bash
cargo run --release -- serve --data /tmp/runs --page web/dist
```

in one dev-container shell (`just dev`), and in another:

```bash
cargo run --release -- run examples/explosion.toml --remote http://127.0.0.1:8088
cargo run --release -- run examples/explosion.toml --remote http://127.0.0.1:8088 --detach
cargo run --release -- remote http://127.0.0.1:8088 list
cargo run --release -- remote http://127.0.0.1:8088 fetch <id>
```

For the page, the browser needs the port: build the image on the host,

```bash
docker build --file Containerfile --tag vibe-rations-solver:test .
```

(the first build fetches Marmousi2, 467 MB, for the page's examples; later ones take it
from the build cache, and so does the web image's build on the same machine)

and start the `solver` entry of `.claude/launch.json` with `preview_start` (it publishes the
container on 127.0.0.1:8090). **Compute** shows "Server", the Threads line says "on the
server", Run steps it and **Runs** lists it; switching to "This browser" runs the threaded
WebAssembly. Afterwards `docker rm -f vibe-rations-solver`: stopping the preview leaves the
container running. `serve --log` prints every request.

**Use a launch.json entry, not `navigate`, for any local origin.** The built-in browser
blocks workers started from inside a worker on origins it didn't start as a preview server.
Threaded WebAssembly needs them, so on such an origin "This browser" hangs at "Switching the
solver" while everything else works. Python's server and static-web-server on another port
fail the same way; a real browser doesn't.

## Rules

- **Never expose the server.** No authentication: localhost plus SSH is the security model.
  Publish the container's port on 127.0.0.1 only. What it does check (`server::guard`, before
  routing) keeps the user's other browser tabs out, not people: it answers only requests
  addressed (Host, RFC 9110 §7.2; RFC 3986's syntax, compared without case or a trailing
  dot) to `localhost` or a name under it, a loopback address, the address `--listen`
  names, or a name given with `serve --allow-host` (repeatable; the solver image gives
  `host.docker.internal`, the dev container's way to a tunnel on its host), at any
  port, which stops DNS rebinding, a page on the attacker's name pointed at 127.0.0.1 (Jackson
  et al. 2009); 400 for a Host that isn't one, two, or none in HTTP/1.1 (RFC 9112 §3.2;
  HTTP/1.0 may leave it out, as no browser does), and a target in absolute form is addressed
  by its own authority (§3.2.2). And of requests that change something (any method but GET
  and HEAD) it answers only those with no Origin (the CLI, curl) or its own (`http://` and the
  Host as sent, port 80 if none), so another site's simple request (Fetch: a POST of
  text/plain, no preflight) does nothing (Barth, Jackson and Mitchell 2008); `null` is
  refused. A GET needs only the Host check: another page can't read the answer, as the server
  sends no CORS header (add none). Anything that isn't a browser and reaches the port can
  still do anything. The page calls its own server only (relative URLs in remote.js); a page
  served from elsewhere can't drive one. `tests/remote.rs`'s
  `requests_for_other_names_or_from_other_sites_are_refused` and
  `names_allowed_by_hand_are_answered` hold it; a raw request with a made-up Host there
  needs `Host: localhost`. Anything wider needs auth first. tiny_http frames a request one
  way only since 0.12.2 (CVE-2026-66752: an ambiguous `Transfer-Encoding` or `Content-Length`
  is answered 400 and the connection closed; `a_request_framed_two_ways_is_answered_once`),
  so an HTTP proxy in front, for that auth, can't have a request smuggled past it
  (`vendor/tiny_http/VENDORED.md`).
- **The image's page is the hosted page** (`Containerfile`): its `marmousi2` and `page`
  stages are web/Containerfile's `marmousi2` and `build`, instruction for instruction, so
  BuildKit makes the same graph of them (the same cache keys: on one machine the second
  image takes both from the first's cache), and the page has every example, Marmousi2's
  made by `examples/marmousi2/fetch.sh` and `convert.sh` as the web image makes them.
  Change the two files' stages together. A fetch that fails, or a file that doesn't match
  its SHA-256 sum, fails the build: no image ships a page without the examples. Each
  image's cache in CI (publish.yaml's `scope`; `mode=max` keeps the stages' layers) holds
  its own copy of the download, 5 MB with gzip, and of the conversion, 57 MB with the
  solver it builds.
- **Paths from clients stay inside the run** (`server::relative`): model files, outputs and
  page files. Keep the refusal tests in `tests/remote.rs` passing.
- **`GET /mode.json` says it is a run server**: `{"server": true}`, `no-store`, whatever
  `--page` holds, or with none. The page asks it before anything under /api/, and a static
  host serves the `{"server": false}` that `web/build.sh` writes, so a static page asks
  nothing that would be a 404 (remote.js's `served`). A server's page is built with it (the
  solver's image), so no older answer needs reading: an older server would serve the
  build's file, and its page would plan as a static one. `tests/remote.rs`'s
  `says_it_is_a_server_whatever_its_page_holds`.
- **The page's two solvers answer the same messages** (`load`, `run`, `pause`, `view`,
  `live`, `npy`, `estimate`, and the inversion's `invert`, `stopInversion`,
  `resumeInversion`, `inversionView`, `modelNpy`; `attach` and `delete` for the server).
  Change worker.js and remote.js together. A `frame` without a section is progress only (live
  pictures off, or a run attached whose wavefield the server no longer holds: `live` false in
  its status, after a restart or once it made room for another run; remote.js then asks for
  no pictures, which would be 409s, and reads traces from the run's outputs). An inversion
  the server no longer holds (`live` false, after a restart) is the same: an `inversionFrame`
  with a note and no section, and no `model` asked for. The page's
  Runs list labels runs in words (`runLabel`), lets a finished run be attached, lists its
  `outputs` as links to download, and deletes one (`DELETE /api/runs/ID`) once the visitor
  confirms.
  **The page sets nothing up on the server before Run** (B3; `docs/notes/server.md`, "The
  page's runs on the server"): it plans a configuration on its own WebAssembly and shows it
  as a set-up would; the first Run makes the run (`POST /api/runs?name=…&key=…`,
  `PUT …/files/<name>` for each it `needs`, `POST …/start` not paused) and follows it. The
  key is Run's own, random (`runKey`), and the server answers a request with a key it has
  made a run for with that run (`create_keyed`, the keys in memory for as long as each run
  is kept), so the POST, tried again after an answer lost or none within `PATIENCE_MS`,
  makes one run, not a second left unstarted for its hour. Before the start is sent, a
  load, an attach, Pause or the page going calls that off and the server is asked to forget what was
  made; after, it is the visitor's started run. A 507 or 400 at start is said in the page's
  words ("The run didn't start: …") and the run made forgotten. Only a configuration the page
  can't plan though it may run (model files too large for its WebAssembly, layers unphysical
  under spheres that may cover them) is set up paused at once to show it, as every one was
  before.
  remote.js serialises run and pause, answers a 409 (a run that has ended: a resume or
  pause twice is no 409) with the run's state, a 404 to Run on a run it set up to show and
  never started (the server forgot it) with `forgotten`, so the page sets it up again and runs
  it, and a 409 to Run on that run interrupted by a restart (`started` false) alike, asking
  the server to forget it (and on another page's so interrupted, attached, alike, without
  asking: it reads "not started" and attaches with no error), follows runs and
  sends run and pause through a dropped connection with `reconnecting` and backoff, and
  drops statuses that are out of date (the `web-app` skill);
  `web/e2e/server.test.mjs` drives the page against `target/release/vibe-rations serve`.
- **tiny_http is vendored, with one fix** (`vendor/tiny_http`, its VENDORED.md;
  `docs/notes/server.md`, "tiny_http 0.12.4, with one fix"). 0.12.0's pool counted a thread
  woken but not yet run as idle, so a page load's burst of new connections could leave a
  file waiting until another connection closed, on idle cores too (a fresh server's first
  load stalled in 8 of 40, and in 0 of 40 since). It drained a body its handler left unread
  into one buffer as long as the client declared, so one request declaring 2^62 bytes
  aborted the server. And it never read out a body sent in chunks, so a request answered
  before its body was read (an upload in chunks, refused with 411) had its connection reset
  under a client still sending, who got a broken pipe in place of the reason, or its next
  request read from the middle of the body. This directory carried fixes for all three
  until 0.12.1 to 0.12.4 (from 2026-12-28) brought them upstream, with both CVEs' fixes;
  upstream reads a body in chunks out only to 256 KiB and then closes the connection, the
  reset again, so the vendored copy reads it without a limit. Keep it: a newer tiny_http,
  or another HTTP server, comes in only with it carried over or
  `a_burst_of_new_connections_is_answered_at_once`,
  `a_body_declared_huge_and_never_read_aborts_nothing`,
  `a_body_in_chunks_and_never_read_resets_nothing` and
  `a_request_framed_two_ways_is_answered_once` passing without it, and `just lint`
  fails if `Cargo.lock` takes tiny_http from crates.io (a `[patch]` that stops matching the
  version asked for is dropped with only a warning).
  `web/e2e/server.test.mjs` loads its pages on the server cold, as a visitor does; it
  warmed the pool first while the stall lasted.
- **Inversions are runs of `kind=inversion`** (`POST /api/runs?kind=inversion`, then
  `PUT …/files/truth.toml`, then `start`): `Status::inversion` has `InversionView::status`,
  `step`/`total_steps` count units (shots, the start, iterations), `GET …/model` draws the
  pictures, and the outputs are `invert`'s (`vp.npy`, `vs.npy`, `rho.npy`,
  `inversion.json`), so `remote list/attach/fetch/cancel` work on them unchanged. Each runs in
  a thread of its own, a unit at a time; the scheduler skips them. Pausing waits for the unit
  in progress; deleting sets `Run::deleted`, which the thread checks before writing. Its
  pictures (`view::Pictures`, cheap to clone) sit in `State::pictures`, so requests never
  wait for a unit. `tests/remote.rs` checks a server inversion ends where a local one does,
  bit for bit.
- **Never hold `Run::shared` while stepping, and take `Run::state` through `Run::state()`**
  (not `.state.lock()`), so requests take turns with the scheduler: std's Mutex isn't fair.
  Status must answer in milliseconds during a run; check it with curl's
  `-w "%{time_starttransfer}"` against a headless run.
- **A panic in a request answers 500 and the server carries on** (`guarded` around `route`;
  every lock through `lock`/`try_lock`, which take a poisoned mutex back). Requests only
  draw, read or replace what a run holds, so a panic leaves it whole; with `.lock().unwrap()`
  one bad picture (a 2D grid's xy section, once) stopped its run for good. Don't unwrap a
  lock in server.rs.
- **The page asks for values, not pictures** (since M4): `section?…&format=f32` (the
  section's values on the nodes, `X-Width`, `X-Height`, `X-Clip`, and `X-Peak`, the largest
  velocity anywhere, for the page's energy sparkline), `underlay?plane&index`
  (the model under it, shade then vp, vs and ρ, once per plane and position for a run;
  remote.js's `underlayOf` takes an older server's shade and vp alone) and
  `gather?component&format=f32&from=F` (each trace's samples from `F` to `X-Recorded`, so
  remote.js fetches only what is new, and everything again once the run ends, when the
  time-dispersion transform has changed every sample). Little-endian floats, as every
  browser's typed arrays are. `section` and `gather` mark the run watched; `underlay` doesn't.
  In the page's 3D view remote.js asks for three sections a frame (yz, xz and xy through the
  view's node), and the models under those the last frame didn't show, one request at a time
  (chosen while a burst of new connections could stall tiny_http, above). With |v| shown it
  also asks for `volume?blocks=B` (`View::volume`: a byte a block, x fastest, with
  `X-Width`, `X-Height`, `X-Depth` in blocks, `X-Stride`, `X-Max`, `X-Clip` and `X-Peak`;
  remote.js asks for 2¹⁹ blocks, half a MiB); with |v| alone, that and no sections. `volume`
  marks the run watched.
  The PNGs stay for the command line and curl: **they take a colour map**
  (`?map=classic|dark|grey` on `section`, `gather` and `model`, classic by default, 400 for
  another; `image::Map`); the inversion's pictures (`model`) are still the server's, in the
  map the page's theme shows.
- **Runs nobody asks about are forgotten** (`server::Forget`, `serve --forget-unstarted`
  3600 and `--forget-paused` 86400 seconds; decision D7): never started (created, or set up
  paused and never resumed; `Status::started`, set by `start` without `paused` and by
  `resume`) an hour after the last request about it, started and paused a day after it; never
  while running; done or failed (or interrupted after it started) kept until deleted. "About
  it" is any request through `find`, which returns a `Visit`: `Shared::visited` notes it when
  it begins and when it ends, and `Run::requests` keeps the sweep off it meanwhile (an upload
  over a slow line). The time since is counted on the monotonic clock (`Shared::asked`), so a
  step of the wall clock (NTP, settimeofday, a VM restored; a test steps it through
  LD_PRELOAD) forgets nothing; the run's `seen` (wall clock, seconds since 1970) carries it
  across a restart (`Forget::unasked`: no less than nothing, so a `seen` in the future counts
  as just now, and no more than the run's time). The sweep (`sweep`, every sixtieth of the
  shorter time, 50 ms to 60 s) writes `seen` into `status.json` when it has moved, not at
  every request. A running run's `step` is written at the end of a chunk once it has moved
  and `server::SAVE_EVERY` (5 s) has passed since the last save (`Shared::step_saved`), so a
  restart after the server was killed finds it a few seconds behind its snapshots, not at
  its start; every chunk would be ten writes a second while watched (the research log,
  "How often a running run's status is saved"). Forgetting and DELETE share `take_out` (under the runs' lock and the run's
  `shared`: marks it `deleted`, which `start`, `resume`, `upload` and `save` check under
  `shared`) and `discard` (takes `state`, so the scheduler's chunk and requests let go, frees
  the wavefield, takes `Run::writes`, which an inversion's thread holds while writing, and
  removes the directory). `upload` makes its file and the directories above it under
  `writes` and checks `deleted` there, so a directory is removed after them or not made
  again, and takes the body with no lock held: DELETE and forget never wait on a client (a
  stalled upload under `state` kept them unanswered for as long as it held the connection),
  and a body that ends after its run was deleted is answered 404, written into the file
  removed. Lock order: `runs` → `shared`, `state` → `shared`, `state` → `runs`
  (`evict`), `keys` → `runs` (`create_keyed`, which holds the keys while it makes a run);
  never `shared` → anything, nothing → `keys`. A `status.json` from before (no `started`, `seen`)
  reads as started if finished, running, or past step 0, and as seen at load (`Status::read`).
- **`POST /api/runs/ID/forget`** deletes a run never started (answering `{"deleted": ID}`, as
  DELETE does) and keeps a started one, running, paused or finished (409, in words); 404 for
  none. The page sends it with `fetch(…, {keepalive: true})` on `pagehide` (remote.js's
  `leave`), for a run it made and never started only: one its Run made whose start isn't
  sent yet, or one set up to show a configuration it couldn't plan (and not while a Run of
  it is on its way, `starting`: the forget could overtake it); when Pause or another
  configuration calls off Run before its start is sent; and when it sets another
  configuration up in place of a run set up to show (remote.js's `forget`; it sent DELETE
  before, which deleted a run another client had started meanwhile); nobody reads the
  answer. It counts
  as a request about the run (`find`), so a started run it keeps is seen. A page closed with
  a started run, running or paused, sends nothing: the run outlives it
  (`web/e2e/runs.test.mjs`).
- **Pause and resume are idempotent:** pausing a paused run, or resuming a running one,
  answers 200 with its status and changes nothing (a request sent again through a dropped
  connection, or by a second client, is no error); from any other phase they answer 409.
- **Headless is inferred, not set:** a run is watched while picture requests (`section`,
  `gather`) keep coming, within `WATCH_WINDOW`. Don't add a flag clients must remember to
  clear.
- **Results must match local runs bit for bit** (`a_remote_run_gives_what_a_local_one_does`).
- **`GET /api/info` names nobody** (crate::machine; `docs/notes/server.md`, "What the server
  says of its machine"): the machine's CPU, cores, threads, memory and kernels, its GPUs and
  what each driver found, in fixed fields and words; no host name, user name or path, and
  never a driver's error text, which goes to the server's log
  (`info_describes_the_machine_and_names_nobody`). The GPUs are asked for at serve's start
  (`GpuSearch`), each driver from a thread of its own in a process of its own (the hidden
  `vibe-rations gpus cuda|opencl [--free]`, `machine::in_processes`), so that a driver that
  faults, aborts or hangs takes neither the server nor the other driver with it
  (`a_gpu_driver_that_crashes_leaves_the_server_running`,
  `a_gpu_driver_that_hangs_keeps_no_other_from_being_asked`), never on a request: a request reads what has been found, and
  at most starts CUDA's free memory being asked again in the background. Its `speeds`
  (`machine::Speeds`) are what finished runs' `run.json` and `inversion.json` recorded
  (`machine::Ran::read`, one way for both: as a run finishes, `Run::step` and `invert` add
  it from the file just written, and at start, `serve` adds those of its done runs that
  `DATA/speeds.json` hadn't), at most `KEPT` (5) of each kind on each device, of 2D runs
  and of 3D ones (the page times runs by 3D runs' alone), newest first; `speeds.json` is written through a file renamed into place, and outlasts the runs
  (`speeds_of_finished_runs_outlast_the_runs_and_the_server`). `remote … info` prints it
  all in words (`remote::describe`, which reads an older server's answer too); there is no
  `--json`, as no other `remote` subcommand has one: `curl …/api/info` gives the JSON.
- **`POST /api/plan` plans what it is sent** (`memory::preview`, as `plan --json`):
  the TOML as the body, or `multipart/form-data` (a browser's `FormData`, `curl -F
  config=@run.toml -F 'm/vp.npy=@vp.npy'`) with the TOML in a part named `config` and each
  model file in a part named as the TOML names it. It never reads the server's own disk
  (`/api/estimate` resolves model files against `--data`, so fails for them) and allocates
  no run, so it answers for runs larger than the server; 400 in set-up's words for one that
  can't run, a model file missing (rho's too), or a form that doesn't parse.
  `server::multipart` reads the form as it arrives, each part straight into its own buffer
  (a 549 MiB form peaked at 921 MiB: the form, then vp and vs decoded). Bodies over
  `server::PLAN_LIMIT` (1 GiB) get 413: before reading when Content-Length says so (curl,
  waiting on `Expect: 100-continue`, sends nothing), else once the limit is passed. The
  page itself plans on its own thread (the same `memory::preview`, model files from the
  examples or opened by the visitor) and measures the run's memory against `/api/info`'s
  `available`; `/api/estimate` stays for its inversions.
- **The page writes the commands for a run server** (its Plan tab, Where: A run server,
  the default when `vibe-rations serve` served it; `settings::commands` in
  `web/src/settings/commands.rs`): the server started as `just remote-up HOST` starts it, written
  out (`ssh HOST '…; docker start vibe-rations 2>/dev/null || docker run … -p
  127.0.0.1:PORT:8088 …'`, so the steps and a bundle's run.sh need no checkout, and a
  `port` is published), `id=$(vibe-rations run --remote HOST --detach F)`, then `remote HOST
  list|attach|fetch|cancel "${id:?…}"` (copied into a shell that didn't start the run,
  bash says the id isn't set; the CLI refuses an empty id, naming `remote HOST list`),
  attach and fetch with `--out out/NAME` as over SSH (not `out/<id>`), and the tunnel as `just tunnel` opens it (`ssh -N -L 8089:127.0.0.1:PORT`);
  `--gpu`, `--shots`, gradients and inversions over SSH in tmux instead (`--remote`
  conflicts with the first two, and takes forward runs only), the GPU's flag (`--gpu`,
  `--gpu=cuda`, `--gpu=opencl`) on gradient and invert lines as on run lines, and `--cpu` on
  `invert --gpu` when the CPU is to take shots beside the card. With threads it writes the
  server's own line, `ssh HOST '… docker run … ghcr.io/vehagn/vibe-rations:main --threads N
  serve …'`. Change `remote-up`'s or `tunnel`'s line or the image and those lines (`IMAGE`)
  together; a test reads the Justfile to hold them alike.
- A run's directory: `config.toml`, model files at their configured relative paths,
  `status.json` (written as `status.json.new` and renamed over it, so a restart after the
  server was killed mid-save finds it whole; `Run::save`), `out/` (what `write_outputs`
  writes, plus `snapshots/`).

## Tests

`cargo test --release --test remote` starts real server processes on free ports: remote vs
local traces, model-file uploads, pause/resume (twice changes nothing), reattach from a
second connection, deletion, refusals, requests from other names or sites (raw requests: a
foreign Host on GETs and a POST, 403 and nothing created; a foreign or `null` Origin on
every method that changes something, 403; its own Origin or none, answered; uppercase,
trailing dots, IPv6 literals, no port, two Hosts, HTTP/1.0 without one, absolute form),
`--allow-host`, a server on `[::1]` (skipped where there is no IPv6, as in the dev
container), a restart (a run paused during a chunk found at the
step the chunk ended; a running one, the server killed 10 s after a step was seen, found at
that step or past it), a 2D run's one-node-thick planes drawn
while it carries on, plans: sent as text or a form with model files, bad input refused, a
67 MiB form planned, and a 413 before the body; and forgetting, with times of seconds
(`Server::start_with`): runs never started gone in their time with their directories, a
paused one kept for its time from a request meanwhile, one uploading slowly kept until its
upload ends (tiny_http reads a body under 1 KiB before handing the request on, so the test
sends 4 KiB), DELETE and forget answered at once during a stalled upload, which leaves
nothing, running and finished runs kept, `started` and `seen` through a restart (a
`seen` in the future counting as just now), a step of the server's wall clock forgetting
nothing (an LD_PRELOAD shim built with `cc`, Linux only; skipped without `cc`), and
`forget`'s answers (runs never started, an inversion's too, deleted; started ones kept, 409;
unknown, 404); a burst of 16 new connections on a fresh server, 60 times, each answered
within 2 s (it failed 47 and 52 of 60 bursts with upstream's pool); and a body declared
2^62 bytes long and never read, which aborted the server, and one read to its end and no
further.
Times measured from the test's side can only be late: watch from before the times start
(set slow runs up first), and wait for a directory, which goes after the run leaves the list.
Start a time only after the set-ups it doesn't measure (with a request about the run): the
paused run's 4 s, counted from its pause, ran out while five more runs were set up beside 14
busy loops (3 of 3 runs).
