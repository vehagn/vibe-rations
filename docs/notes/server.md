# Notes on the run server (`vibe-rations serve`), its client, and the page's runs on it

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **tiny_http 0.12.4, with one fix** (2027-01-02, with Renovate's first updates;
  `vendor/tiny_http/VENDORED.md`). Upstream released 0.12.1 to 0.12.4 from 2026-12-28, the
  first releases since 0.12.0, and they hold the three fixes this directory carried (the
  pool's lost wake-up, a body declared huge read through a small buffer, a body in chunks
  left unread read out) and the fixes for both CVEs of 2026-07-28, which "Remote runs"
  below judged unfit in a fork's version. Upstream's body in chunks is read out only to
  256 KiB; past that the connection closes after the answer, so that a client can't hold a
  thread. Against the server's tests, 0.12.4 as published failed two of 39:
  `a_body_in_chunks_and_never_read_resets_nothing` (its client, refused first, then sends
  16 MiB: a broken pipe after 5 chunks of 64 KiB, the reset the old fix was for) and
  `an_upload_says_how_long_it_is` (a `Content-Length: some` answered 400 by tiny_http,
  where `serve` answered 411). So 0.12.4 is vendored with the limit lifted, one line, and
  the test now expects the 400: tiny_http refuses a length that isn't one before `serve`
  sees the request, as RFC 9112, 6.3 has a server do. `a_request_framed_two_ways_is_answered_once`
  holds CVE-2026-66752's fix: a request whose body's end two readers could put in different
  places (a `Transfer-Encoding` beside a `Content-Length`, one not ending in `chunked`, two
  lengths that differ) and a header with a bare LF each get one 400 and a closed
  connection, where 0.12.0 answered the smuggled request too. So a proxy in front of `serve`
  no longer needs tiny_http's framing made strict first; it still needs the authentication
  any wider exposure does. Renovate waits for approval on tiny_http's releases
  (`renovate.json5`), since it would take them from crates.io, which `just lint` refuses.

- **The solver image's page has Marmousi2's examples** (M6 B2, 2026-12-10; the
  `remote-runs` skill). The root `Containerfile` has web/Containerfile's `marmousi2` stage,
  instruction for instruction, and its `page` stage copies the model files in before
  `web/build.sh`, as web's `build` does. Before, `build.sh` left `marmousi2-*` out of the
  page `serve` serves, saying so only in the build's log, since the context holds no
  `data/`: six examples where the hosted page has nine. Nothing more is shared than the
  stage's text and its two scripts: a Containerfile can't include another, and taking the
  files from the web image (`COPY --from=ghcr.io/…`) or a bake target would make one image's
  build need the other. The same instructions are enough to share the work: converted to
  LLB by BuildKit's own frontend (v0.24.0 as a Go program, as no daemon was at hand), the
  two `marmousi2` stages are one graph and the solver's `page` is web's `build`, each the
  same for amd64 and arm64, so a two-platform build makes them once, and on one machine the
  second image takes both from the first's cache. A fetch that fails (curl's exit, as with
  no network) or a file that isn't the checksums' fails its `RUN` and so the build, as it
  already did the web image's: neither ships a page without the examples. CI keeps a copy
  in each image's cache scope (`mode=max` keeps the stages' layers): the download is 5 MB
  with gzip (the SEG-Y are mostly repeated values), the conversion 57 MB with the solver it
  builds. The image's page grows by 0.35 MB compressed (the six model files the three
  examples name), which `just remote-update` fetches with each new page over gauss's
  metered line.

- **What the server says of its machine** (M6 B2, 2026-12-10; the `remote-runs` skill). `GET
  /api/info` gives, besides what it gave (version, threads, `available`), what a planner
  needs to know about the machine it plans for: `machine` (crate::machine::Machine: the CPU
  as the system names it, physical cores where known, logical threads, memory in all, the
  kernels) and `gpus` with `gpu_search`. The CPU's name comes from `/proc/cpuinfo`'s `model
  name`; ARM's kernel gives none, and then the board's `Model`, the SoC's `Hardware`, or the
  implementer's and part's numbers stand in (raw: `lscpu` names them from a table, which
  would be one more thing to keep up). Physical cores are distinct (`physical id`, `core
  id`) pairs, else distinct sysfs `thread_siblings_list`s, else unknown: a processor without
  both ids leaves them unknown rather than short. **The GPUs are asked for once, off the
  request path** (`GpuSearch::start`, a thread for each driver at serve's start: a driver's
  library can take seconds to load), **each driver in a process of its own** (fixed
  2026-12-10: `machine::in_processes`, the hidden `vibe-rations gpus cuda|opencl [--free]`
  printing a line of JSON). Asked in the server's own, behind only `catch_unwind`, a driver
  that faulted or aborted (a broken ICD or libcuda; fakes that write through a null pointer
  or call abort) ended the server at every start, before it answered anything, though
  `run` on the CPU worked; one that hung as it was loaded held the dynamic loader's lock,
  which a thread's start takes, and the server answered nothing more; and CUDA hung in
  `cuInit` kept OpenCL from being asked, its GPU unlisted, as the drivers were asked one
  after the other. Now the asking process ends, the driver is `failed` and the log says
  how (`ended with signal: 11 (SIGSEGV)`), and a hung one leaves the search unfinished, the
  other driver answered, CUDA's free memory asked again once CUDA has answered. The asking
  process ends itself (`_exit`, as the loader's lock may be held) once the server that
  asked has gone. `tests/remote.rs` builds such drivers with `cc` as libraries that fault,
  abort or hang as they are loaded. The answer says where the
  search is (`finished`) and what each driver found in fixed words (`gpus`, `no_driver`,
  `no_gpu`, `failed`), never the driver's own, which can name a library's path
  (`VIBE_RATIONS_OPENCL`); the server's log has those. OpenCL's library with no driver
  registered (ocl-icd alone, as in the dev container) counts as no driver; a CPU's OpenCL
  device isn't listed. **CUDA's free memory is refreshed lazily**: a request that finds it
  over `machine::FRESH` (60 s) old starts one refresh in the background and answers with the
  old figure and its `checked` time. Asking takes a context per card (a fraction of a second
  and some of its memory): per request is too much for clients that poll every few seconds,
  and a context held for the server's life would keep that memory from runs and shut other
  programs out of a card in exclusive-process mode. OpenCL can't say what is free. Nothing
  names the machine or anyone on it (the repository is public, and so are answers pasted
  from it): `tests/remote.rs` checks the answer's fields are only those, and that the host
  name, user name, home and data paths are not in it. With `machine` and `gpus`, **`speeds`
  are what a planner's machine profile holds, measured** (`Profile` in
  `web/src/settings.rs`: a speed range at an order, cores, memory, a GPU's memory; the
  built-in profiles' figures were read off runs by hand): each finished run's
  `mcells_per_second` = `forward_runs` × `cell_updates` / `wall_seconds` / 10⁶, a forward
  run's Mcell/s at its `order` (`cell_updates`: the configured nodes, absorbing layers
  included, halo not, × steps), the definitions in crate::speed (a run's time its stepping,
  not set-up, outputs or a server's pauses; a gradient as the middle of the planner's range
  of forward runs, so a profile at that speed centres `estimate_time`'s range on the time
  taken; an inversion its runs as they happen, each one's set-up with its stepping, so a
  profile of inversions' speeds adds no set-up to an inversion, `Profile::set_up_in_speed`:
  adding it again timed a sphere inversion that took 14.9 s at 18.7–20.1 s, fixed
  2026-12-10). Speeds depend on the grid's size (cache),
  the order, threads and kernels, so each comes with them, and on the device, so they are
  kept by kind and device, 2D runs apart from 3D ones (a planner takes 3D runs' alone, and
  the page's first examples are 2D): at most `KEPT` (5) of each, newest first, enough to
  see whether a figure holds. Each is read from the file its run wrote (`Ran::read`), as the run ends and
  at the server's start, never put together apart from it, so that the list and the outputs
  agree; the list is kept in `DATA/speeds.json`, so that deleting runs (which forgetting
  does) loses none. **A run whose stepping overlapped other work is no measure of the
  machine** (fixed 2026-12-11): an inversion steps in a thread of its own, beside the
  scheduler's runs, and each takes every core, so both went at about half speed and were
  listed as the machine's. The server counts what is stepping (`server::Load`), and a run or
  inversion that stepped while anything else did, or while something began and ended in
  between, writes `"shared": true` with its speed (`Speed::shared`); `Ran::parse` lists none
  of those, and the Plan tab's Import refuses such a file, saying why. Runs the scheduler
  steps one after the other don't share: each chunk has the cores to itself. `remote … info`
  prints it in words and has no `--json`, as no other `remote` subcommand has one.

- **The page's runs on the server** (M6, 2026-12-09; decision D7; B3, 2026-12-23; the
  `web-app` and `remote-runs` skills). Served by `vibe-rations serve`, the page set a run
  up paused to show a configuration, and every visit left one behind. **Since B3 the page
  sets nothing up there until Run**: it plans the configuration on its own WebAssembly
  (the note "The model before Run is planned on the page") and shows it as a set-up would,
  asking the server nothing but what it is (`GET /api/info`, whose kernels go in the
  planned info) and the list of runs; the first Run makes the run (remote.js's `create`:
  `POST /api/runs`, a PUT per model file, a start not paused), answered by `started` with
  the server's info, whose step total app.js takes (spheres can hide a layer the plan
  counts). `web/e2e/before-run.test.mjs` holds the page to it: what it asks before Run,
  the server's memory then (7 MiB, under 32), the picture a paused run's pixel for pixel,
  and the refusals at load and at Run.
  What the code doesn't show: (1) **one record of Run making its run** (`making`:
  the generation it began in, the run's id once made, whether its start is sent) and a
  generation that every load, attach, delete of the run shown or being made, and the
  solver's end renews (`renew`): Run whose generation is gone, or that was called off, says
  nothing more of it but the answer to its request;
  before its start is sent what it made is forgotten, after, it is the visitor's started
  run, which the server keeps (D7). Run and Pause carry the generation they were pressed
  in (`load`), so one pressed for the configuration shown does nothing to a run attached
  since. The engineering review's race harness found three defects this closes, each now a
  test (remote.test.mjs's A, B and C): a run attached while Run's start was on its way was
  then told it had started Run's run; the page going while a model file was on its way
  left the run made for the server's hour; a view changed meanwhile asked the server for a
  frame of a run not yet started. **An inversion started or attached renews nothing**: on a
  run server it runs beside the run (app.js pauses nothing for it there), and attached it
  puts its start in the editor, not in place of what is shown. When it did, a Run whose
  start was on its way was dropped and ran on the server unfollowed (Run again made a
  second), and a configuration still being planned was never shown, Run disabled. (2) **Pause before Run's start is sent calls Run off**
  (`callOff`): what it made is forgotten at once, the rest of its files and its start
  aren't sent, and the page reads "Ready to run" over the planned picture, a paused run's
  first frame bit for bit; after, Pause waits for the start's answer and pauses, through
  `controls`. From the press the button reads "Pause", as the run bar's does (app.js's
  `ask`): it read "Run" while the run was made, seconds, and a visitor pressing it again to
  make sure called Run off. **Called off or replaced, Run stops waiting at once** (`making.stop`, an
  AbortController that `callOff` and `renew` abort): a model file on its way is given up
  (fetch's abort, so no 404 for it once the run is forgotten), and the request that makes
  the run is left to answer, the run it makes then forgotten. Pause and the next
  configuration's Run wait their turn behind Run in `controls`, so before, a request Run
  waited for that nobody answered (a tunnel that died) held them for good, and a file on a
  slow line for as long as its rest took (a 35 MiB file at 2 MiB/s, paused 2 s in: 11.9 s),
  the next configuration's Run disabled meanwhile. (3) **The page going** (`pagehide`: remote.js's `leave`, which must send
  inside the event, so it is a method app.js calls and not a message) calls off Run whose
  start isn't sent, forgets what it made with fetch's `keepalive` and lets the planned
  configuration go, and says so, so that a page brought back from the back-forward cache
  (`pageshow`, `persisted`) plans it again; with nothing made it asks nothing and keeps
  the configuration. A started run, running or paused, outlives the tab, since a long run
  on another machine is what server mode is for, and so does one whose start is on its
  way: a forget on another connection could reach the server first and delete the run the
  visitor had just started (3 of 3 tabs closed 20 ms after Run, the Run held 150 ms on its
  way by a proxy, before B3). (4) **What the server refuses at Run is said**: a 507 (not
  the memory now), a set-up's 400 or a 409 for a file still needed, and a failure to make
  the run or send a file, forget the run made and say "The run didn't start: …" (a 507's
  words add that finished runs in the list can be deleted), status "Not started", Run
  enabled, the planned picture kept. A start whose answer a lost connection took is tried
  again, and its 409, the run started already, read from the run's status. The start and
  that status follow a run, as Run and Pause do, and give up after `PATIENCE_MS` without an
  answer (the note "The page's tests pause a run at a step, and its requests to a run server
  give up"); the server answers a start once it has set the run up, so a set-up longer than
  that reads "Reconnecting…" until a start sent again finds it started. **The request that
  makes the run is tried again by its key**: Run sends a random one of its own
  (`POST /api/runs?…&key=`, remote.js's `runKey`), and the server answers a key it has made a
  run for with that run (server.rs's `create_keyed`, the keys kept in memory for as long as
  each run is), so a try again after an answer lost on its way, or none within its patience,
  makes no second run; it did, the first left unstarted for the server's hour. Its body is a
  configuration, so it has a patience too. A model file's request has none: a patience
  counts to the answer's headers, which come once the whole body is up, and a model file
  may take longer to go up a slow line. (5) **Before
  Run, and while Run makes the run**, frames are planned (`plannedFrame`): zero sections
  (clip and peak 0), the planned model under each plane the last frame didn't show (none
  over 4096 × 4096 nodes, which the info list says Run draws), |v| in a volume of one
  block that holds nothing, the gather's zeros with none recorded; Traces (.npy) gives the
  planned zeros (it asked for `/api/runs/null/traces/…` in the first prototype). The
  planned configuration is freed once: by the next load, Run's start, an attach, the page
  going during Run, the solver's end. (6) **The one exception to "nothing on the server
  before Run"**: a configuration the page can't plan though it may run, model files too
  large for its WebAssembly (`planned()`'s `fallback: "large"`) or layers that are
  unphysical alone under spheres that may cover them (`"spheres"`), is set up on the
  server, paused, to show it, as every configuration was before (`setUpToShow`), the info
  list saying why ("These model files are too large for this page to plan; the server sets
  the run up to show it.") until Run runs it (app.js's `infoNote`: Run resumes the run, and
  no new info replaces the list, so the note stayed through Running and Done, in the
  present tense). Only such a run is ever one the page set up and nobody
  started, and what follows in this note is its: the page has the server forget it when it
  goes and when it sets another configuration up in its place (remote.js's `forget`, which
  sent DELETE before), there once the pictures of it already on their way are in
  (`frames`), which would otherwise find it gone: a 404 in the console, and a failure of
  the page's tests (2 of 5 runs, attaching right after set-up); a view whose status was on
  its way as the page let the run go draws nothing (`redraw`; it framed `this.id` as read
  then, null, and asked for `/api/runs/null/section`); a page brought back sets it up
  again; and Run on it once the server has forgotten it (a 404, after an hour without a
  word about it) sets it up again and runs it (a `state` with `forgotten`), as does Run on
  it once a restart of the server has interrupted it (a 409, and a status with `started`
  false), the server then asked to forget it, as it has nothing to keep (before, each Run
  said "The run stopped: the server stopped during the run", until the page was reloaded).
  The page takes `forgotten` whatever request came after it, and runs the configuration
  again only if Run is still the latest: dropped as out of date behind a Pause pressed
  before Run's answer, it left Run doing nothing until a reload, as the solver had no run
  left. Those paths are the fallback's and an attached run's (below), so they stay:
  removing them once nothing page-made waited unstarted, as the review proposed, would
  have broken the fallback. (7) **The words**, measured in 14 px DejaVu Sans with it
  forced on the page, the name's too: "Setting up" from Run to the start's answer, the
  page's word for any set-up; once the files have taken a second, "Sending vp.npy, 2 of 3"
  (158.1 px), the name cut from its start (`sendingWords`) to no fewer than eight
  characters, else "Sending 2 of 3" (101.6), else "Setting up" still, in the status line's
  room (app.js's `statusRoom`): no wider than "Starting the solver again", the widest it
  says otherwise (173.4), since a visitor's file name can be any length ("Sending
  25m-smooth1000-vp.npy, 1 of 3", 287.4, widened a 320 px page to 408), and **on a phone,
  where the status shares a line with the page's name, no wider than leaves the name its
  letters and the 12 px gap after them**: 110 px at 412 ("Sending 1 of 3", 8 to spare), the
  whole name at 1280. "Not started" (79.1). It said "Setting up on the server" (170.4),
  which ran 48 px into the name's letters at 412 px and 100 at 360, and the files' words
  were cut to 173.4 px alone: the 10 px to spare this note claimed at 320, 360 and 412 px
  were the words against the theme's select, not the name. **At 320 and 360 px no status
  fits beside the name in DejaVu Sans, the page's own before B3 neither**: its letters end
  at 181 px, leaving the words 18 and 58 px, so "Setting up" (72.3) runs 42 px into them at
  320 and 2 at 360, "Ready to run" 60 and 20; a layout's decision, left
  (`before-run.test.mjs` holds the page to it: at 412 and 1280 px every status said while
  Run makes its run keeps off the name, at 320 and 360 it says "Setting up" alone). The
  info list's notes wrap in three to six lines; the phone's run bar holds no words of
  these.
  The server decides, not the page: it keeps (409) a run anyone has started, which DELETE
  deleted when another client had run the page's paused run, unseen, as paused runs aren't
  polled; and the page counts a run started from any status that says so (`started`), not from
  its phase and step. Pausing a paused run or resuming a running one answers its status, so a
  409 to Run or Pause means the run has ended. In Playwright, `page.close()` fires `pagehide`
  and the keepalive request reaches the server; `context.close()` doesn't (no request), so
  `lib.withPage` forgets nothing as it closes and the tests of it (`web/e2e/runs.test.mjs`, a
  server of its own) close the page. **The Runs list** labels runs in words (`runLabel`: name,
  "FWI", "running, 40%", "done", "results only") and shows the run the page is on; a
  finished run attaches, with its output files to download and **Delete this run…** behind a
  `confirm`. A finished run the server no longer holds live (`live` false: after a restart, or
  freed for another run) is results only: remote.js asks it for no pictures and reads its
  traces from `outputs/`, since every picture or traces request would be a 409, which the
  page's tests count as errors. Labels are cut by measurement in the page
  (`getComputedStyle(select).font`, in the select's width less its padding and 24 px),
  again when the select is resized (`ResizeObserver`): the narrowest select is the 1280 px
  sidebar's (288 px), not a phone's (304 px), and a long name such as "marmousi2-central ·
  done · results only" measures 275 px in DejaVu Sans at 14 px, more than either holds.
  **What a closed select shows of its text** is its width less 36 px in Chromium, measured
  from pixels (a row of blocks wider than it against no text, at 360, 412 and 1280 px, light
  and dark): its padding of 8 px each side, 4 px more before the text, 16 for the arrow.
  Less 28, the Plan tab's rule, every name cut to fit ended 1–8 px past it ("· don"); the
  page keeps 4 px to spare besides. The words besides the name must fit beside three letters
  of it in the narrowest, 248 px: "sph… · inversion · interrupted · results only" measured
  303, so an inversion is "FWI" (the tab's name) and an interrupted run, never held after a
  restart, isn't called "results only" (`web/e2e/runs.test.mjs` labels every kind, phase and
  hold). One a restart interrupted before anyone started it has no results and no files: it
  reads "not started", as before, with nothing under the list (it read "interrupted", over
  "Results only: …" and "Outputs: 0 files, 0 B"). Another page that attaches it from the
  list shows it as not started too, ready to run with no error, and Run there shows its
  configuration again as that page's own (planned, and made a run by the Run that follows),
  leaving the run interrupted to the page that set it up, or to the server in its time
  (attaching it said "The run stopped: the server stopped during the run", under a list that
  said "not started", and so did each Run). The e2e tests of the run set up to show
  (`web/e2e/runs.test.mjs`) show its `hidden`, a layer no rock could be that a sphere covers
  whole, which the page can't plan and the server sets up (not among `fixtures/`, every one of
  which planned.rs's tests plan).

- **The server forgets runs nobody asks about** (M6, 2026-12-09; decision D7, the
  maintainer's; the `remote-runs` skill). Every visit to a page served by `vibe-rations
  serve` left a run set up paused on the server for good (since B3 the page makes its run at
  the first Run, the note above). Now a run never started (created,
  or set up paused and never resumed: `Status::started`) goes an hour after the last request
  about it, a started run that is paused a day after; a running run never, since a long run
  on gauss is what server mode is for, and a finished one is kept until deleted. Interrupted
  by a restart, a run goes by whether it started: never started, as such; started, kept as a
  failed run is. The times are `serve --forget-unstarted` and `--forget-paused`, in seconds.
  "The last request" is any under `/api/runs/ID` (`find`'s `Visit`, set when a request begins
  and ends; one under way, an upload over a slow line, holds it off), not the list of runs.
  The time since is counted on the monotonic clock (`Shared::asked`): counted on the wall
  clock, a step of it (NTP correcting it, settimeofday, a VM restored) forgot runs D7 keeps,
  every paused run for a step of a day, and a `seen` in the future kept a run that much
  longer. The wall clock's `Status::seen` only carries it across a restart (no less than
  nothing, no more than the run's time); the sweep writes it into `status.json` when it has
  moved, not at each of the several picture requests a second.
  Status files from before read as started if the run finished, was running or took a step,
  and as seen when loaded, so an upgrade forgets nothing at once. Pausing a paused run, or
  resuming a running one, now answers its status (200), not a 409: a request sent again
  through a dropped connection is no error. `POST /api/runs/ID/forget` deletes a run never
  started and keeps (409) a started one: the page sends it on `pagehide`, with fetch's
  `keepalive`, for a run it made and never started (one its Run made whose start isn't sent
  yet, or one set up to show a configuration it couldn't plan: the note above), and a
  started run, running or paused, outlives the tab. Forgetting is deleting, and shares
  DELETE's code (`take_out`,
  `discard`); getting that right needed: (1) the decision taken under the runs'
  lock (which `find` takes) and the run's status lock, with `deleted` set there and checked
  there by start, resume, upload and every save, so none acts on a run already decided
  against; (2) the directory removed only after the scheduler's chunk and requests have let
  go (`state`), and after an inversion's thread has finished writing (`Run::writes`), which
  it then skips, else a write recreates what was removed; (3) an upload making its file
  under `writes`, and taking its body with no lock held: under `state`, a stalled upload (a
  laptop's lid shut, a tunnel hung) kept DELETE and forget unanswered for as long as the
  client held the connection, the run already off the list. In the tests, a time measured from outside can only be late: a first version
  watched after setting up a slow run, saw a run go 3.2 s after its 1.5 s, and failed 3 of 3
  suite runs; and a time must start after the set-ups it doesn't measure: a paused run's 4 s,
  counted from its pause, ran out while five more runs were set up beside busy loops (3 of 3
  runs with 14 on 4 cores, 4 of 5 suite runs with 8), so a request about it starts it once
  they are; tiny_http reads a body under 1 KiB before it hands the request on, so a slow
  upload test needs a larger one.

- **Remote runs** (`vibe-rations serve`, `run --remote`, `remote`; README, "Remote runs").
  The server keeps runs by id in its data directory and steps them in one scheduler thread,
  a chunk of about 0.1 s at a time; request threads draw pictures between chunks under the
  run's lock. It listens on localhost (0.0.0.0 inside its container, published on the host's
  127.0.0.1): SSH is the security, so never publish it more widely without adding
  authentication. **Other sites' pages are refused** (fixed 2026-12-10, `server::guard`;
  README, "Other sites' pages"): the user's browser was the way round SSH. Any page it had open
  could send `serve` a simple request (Fetch: a POST of text/plain, no preflight) and create,
  start or forget runs blind (Barth, Jackson and Mitchell 2008), and a page on a name its owner
  points at 127.0.0.1 (DNS rebinding, Jackson et al. 2009) was the server's origin to the
  browser and read everything: in Chromium, a page on another origin created a run with
  `fetch(…, {mode: "no-cors", method: "POST"})`, and one on a name resolved to 127.0.0.1 read
  `/api/runs` and a run's configuration. Both show in headers a page can't set (Fetch's
  forbidden request-headers), checked before routing. **Host** (RFC 9110 §7.2) must be a name
  the server is reached by: `localhost` and names under it (which no registrar may grant, RFC
  6761 §6.3), loopback addresses (`::ffff:127.0.0.1` too), the host `--listen` names and the address
  bound unless unspecified (0.0.0.0: its clients use some other name, and `serve` then
  says it serves on the loopback address, fixed 2026-12-11: it said 0.0.0.0, which a
  browser or the CLI sends as Host and is refused), and `--allow-host`
  names (repeatable), at any port. `host.docker.internal`, the dev container's way to a
  tunnel on its host, is one of those since 2026-12-11, given by the solver image's command
  (`Containerfile`'s CMD), not by `serve` unasked: like any name, it is only as safe as the
  DNS that answers for it on the user's machine (a network's resolver may, as `.internal`
  is no registrar's). `--allow-host` is not for a proxy serving the page over https: its
  page's changes carry an https Origin, refused. Hosts are
  compared as RFC 3986 compares them (case, one trailing dot, IPv6 by value; IPv4 dotted
  decimal only, so `2130706433` is a name and refused). 403 otherwise; 400 for a Host that
  isn't RFC 3986's `host [":" port]`, for two, and for none in HTTP/1.1 (RFC 9112 §3.2). A
  request without Host in HTTP/1.0 is answered: browsers always send one, and a program the
  check can't stop anyway. A target in absolute form (`GET http://host/path`) is addressed by
  its own authority, Host aside, as RFC 9112 §3.2.2 has a server do, and routed (it was a 404,
  taken as a page file). **Origin** must be absent (the CLI's ureq, curl, Node's fetch) or the
  request's own (`http://` and the Host as sent, port 80 if none) on any method but GET and
  HEAD; `null`, which browsers send for a page over https posting to http or with no
  referrer, and two Origins, are refused. GETs aren't Origin-checked: another page can send
  one but not read the answer (no CORS header is sent), and they change nothing but a run's
  `seen` and whether it is watched. The answer names neither the Host sent nor the names
  allowed (answers get pasted). It is no authentication: anything that isn't a browser and
  reaches the port does what it likes. A proxy serving the page over https would need its
  origin accepted besides, and authentication, before `--allow-host` is enough. **A run's
  files and outputs come back as data** (fixed 2026-12-11, `Reply::data`): bytes (a TOML
  file as text), `Content-Security-Policy: sandbox`, `Content-Disposition: attachment`. A
  configuration may name a model file anything, and one named `.html` or `.svg` was served
  as a page of the server's own origin, where its script could do all the page does; the
  page fetches what it reads, so nothing of it changed. **An upload says how long it is**
  (2026-12-22): a `PUT …/files/…` without a `Content-Length` is refused (411) before
  anything is written, and one that brings fewer bytes than it declared is refused after
  (400), the run needing the file as before. A connection lost on the way ends a body
  with no error, and tiny_http's chunked decoder reads a chunk cut short as the body's
  end, so a part of a file was the run's file and the run started on it. Both clients
  declare the length (the page's `fetch` of a buffer, ureq's of a `File`), and a client
  that doesn't hears why, whenever it sends its body (below, "A body in chunks left
  unread"). A raw request
  in a test needs `Host: localhost` (three sent `Host: x`). The page and the CLI share the
  API; `web/www/remote.js` answers the worker's messages so `app.js` drives either solver the
  same way. A run the page set up but
  never ran is forgotten when replaced or when the page goes, and the server forgets runs
  nobody asks about (the notes above, "The page's runs" and "The server forgets"). After a server restart, finished runs keep their
  results and set-up ones are interrupted (no checkpoints yet), at the step last saved in
  their status. A paused run's is where it stopped: a run paused during a chunk stops where
  the chunk ends, after the pause has answered and saved its status, so the scheduler saves
  it again then (a restart put it back by up to a chunk, 40 steps to 37 on the page). A
  running run's is about where it got to (fixed 2026-12-10): the scheduler saves its status
  at the end of a chunk once its step has moved and `server::SAVE_EVERY` (5 s) has passed
  since the save before, so a restart finds it at most that and a chunk (2 s headless)
  behind its snapshots. Only its start, a resume and the sweep (once a minute with the
  default times) saved it before: restarted within a minute of its start, a run that had
  reached steps 433–716, its snapshots written that far, read step 0. It can't go on from
  there (no checkpoints), so a few seconds behind is enough; every chunk would be ten writes
  a second while watched. `status.json` is about 60 bytes a receiver (7–15 kB for the
  examples, 130 kB with 2001), about a millisecond a write under the status's lock: 116–250
  MB a day at 5 s, 2.2 GB with 2001 (the research log, "How often a running run's status is
  saved"). `a_running_run_is_found_near_where_it_got_to_after_a_restart` kills the server
  (SIGKILL) 10 s after it saw a step and finds at least that step. A save writes
  `status.json.new` and renames it over `status.json`, which replaces it whole (fixed
  2026-12-10): truncated and written in place, it read torn in 97–98% of reads while saved
  in a loop, and a server killed mid-save left a status the restart skipped, the run gone
  from the list (`a_status_is_found_whole_while_it_is_saved`). Nothing is synced (fsync), so
  after a power cut a file system may still find it empty. The dev container has
  no SSH agent, so its CLI reaches remotes through a tunnel opened on the host
  (`http://host.docker.internal:8089`); `--remote user@host` itself (the CLI's own tunnel) is
  untested against a real remote. `tests/remote.rs` checks remote traces match local ones bit
  for bit. In the built-in browser, open local servers through `.claude/launch.json` entries
  (`solver`), not `navigate`: on other origins it blocks nested workers, which threaded
  WebAssembly needs (the `remote-runs` skill). A run is headless (`Status::headless`) when
  nobody has asked for its pictures for 5 s; it then steps in ~2 s chunks instead of 0.1 s
  and draws nothing: 18.7–19.6 s against 21.3–22.1 s watched (4.9 M nodes, 4 cores), about
  12% less. **A run's locks:** std's Mutex isn't fair, and with one lock per run the
  scheduler took it straight back after each chunk, so a status request could wait out a
  whole headless run (and a first measurement, which found no difference, was an artifact
  of picture requests starving the same way). Status lives in `Run::shared`, never held
  while stepping; requests for the wavefield go through `Run::state`, which registers them
  so the scheduler lets them in before its next chunk. A panic in a request answers 500
  (`guarded`) and the locks are taken back despite the poison (`server::lock`): unwrapped,
  one bad picture (a 2D grid's xy section) once stopped its run for good. **A burst of new
  connections stalled** (seen 2026-11-28, fixed 2026-12-09 in a vendored tiny_http,
  `vendor/tiny_http/VENDORED.md`; the log's "A burst of new connections on the run
  server"): tiny_http 0.12 runs each connection, for as long as it stays open, on a pool
  that wakes one idle thread per new connection and counted a woken thread as idle until it
  ran. `TaskPool::spawn` queued a connection with a `notify_one` whenever that count was
  above 0, so a connection that arrived while a woken thread hadn't run yet was queued with
  a wake-up that reached nobody, and waited until another connection's task ended: a
  keep-alive connection closing, which in `web/e2e/server.test.mjs` was the stalled
  `page.goto`'s own 60 s timeout (the browser doesn't give up within a minute). Busy cores
  weren't needed: a woken thread took 0.05–0.6 ms to run on idle cores here, and Chrome
  opens a page's new connections 10–40 µs apart (the M3 review, 2026-12-02, with the pool's
  spawns logged). Now `spawn` starts a thread when no more threads are counted idle than
  connections are queued, since each one queued has claimed one of them. A first page load
  on a fresh `vibe-rations serve`, with nothing warming it, stalled in 8 of 40 loads with
  upstream's pool (12 of 40 in the M3 review) and 0 of 40 with the fix; 16 connections at
  once on a fresh server left some unanswered in 47 and 52 of 60 bursts, and in none of 600
  with the fix (`a_burst_of_new_connections_is_answered_at_once`). tiny_http 0.12.0 is its
  latest release; tiny_http_dh 0.12.4, a fork, makes the same change among larger ones (at
  most 64 threads, a queue that refuses connections past 256), so the one line was
  vendored instead. A newer tiny_http, or another HTTP server, must pass that test and
  the two of bodies left unread (below), and `just lint` fails if `Cargo.lock` takes tiny_http from
  crates.io (a `[patch]` that stops matching is dropped with only a warning).
  `server.test.mjs` no longer warms the pool before each page, as it had since 2026-12-02
  (16 connections opened one at a time, each once the one before was answered): without
  that, it passed 9 of 9 runs with the fix, and with upstream's pool 3 of 6 runs failed on
  a `page.goto`'s 60 s timeout (4 of their 54 pages). **A body declared huge and never
  read aborted the server** (found 2026-12-10 in tiny_http_dh 0.12.4's changes;
  VENDORED.md): as it drops a request, tiny_http reads and throws away what the handler
  left of its body, and 0.12.0 read it into one buffer as long as the client declared, so
  one request declaring 2^62 bytes to any path `serve` answers without reading the body (an
  upload to a run gone meanwhile, a refusal) aborted it (SIGABRT), every run's wavefield
  with it. It reads 4 KiB at a time now, as the fork and upstream's unmerged pull requests
  #290 and #294 do (`a_body_declared_huge_and_never_read_aborts_nothing`, which failed 3 of
  3 runs before). **A body in chunks left unread reset its connection** (found 2026-12-22,
  from a test another thread saw fail once; VENDORED.md; the log's "A refused upload's
  connection, reset"): tiny_http read out what a handler left of a body with a length and
  never one sent in chunks, so the 411 an upload in chunks gets (above) left its body in
  the connection. A connection that closed then closed on unread data, or under a client
  still sending, which Linux answers with a reset: the client's sending fails (`EPIPE`, or
  `ENOTCONN` from a half-close), and a reset can cost it the answer (RFC 9112 §9.6).
  Python's `http.client`, which sends a whole body before it reads, got a broken pipe in 39
  of 40 such uploads and the 411 with its reason in one, where curl, which reads while it
  sends, was told either way; on a connection kept open the next request was read from the
  middle of the body (a 400). `ReadOut` in the library's `request.rs` now reads such a
  body to its end as the request is dropped, 4 KiB at a time, and nothing past it
  (`a_body_in_chunks_and_never_read_resets_nothing`: its client hears the refusal first,
  then sends 16 MiB, which without the fix broke after 1 to 58 chunks of 64 KiB, so a short
  body would have passed now and then). **A raw-socket test that fails now and then with
  `ENOTCONN`, `EPIPE` or `ECONNRESET` is the server closing on a body it hasn't read, not
  the machine**: `an_upload_says_how_long_it_is`, whose client half-closes after its body,
  failed 4 of 800 runs beside 24 busy loops, and that client made to wait 0.3 s before its
  body in 40 of 40 uploads in chunks; 0 of 2,400 and 0 of 40 since. To find such a fault,
  put a wait where the race is and see it fail every time; to hold it, order the client's
  steps so that the worst order is the only one (the answer read first, the body sent
  after). The reading is the client's
  to end, as with a length: a body never finished holds its request's thread until the
  connection closes. And the body is read whether or not its client was told to send it:
  one that asked `Expect: 100-continue`, was refused without one, and neither sends its
  body nor closes has its next request read as the body (RFC 9110 §10.1.1 has a server
  close or go on reading; with a length that request waits unanswered, as it always did,
  and in chunks it now gets a 400 where it was answered; curl closes the connection
  there). **tiny_http's two CVEs** (2026-07-28; checked 2026-12-10, VENDORED.md)
  don't reach `serve` as it is used: CVE-2026-66752's request smuggling (any
  `Transfer-Encoding` read as chunked, `Content-Length` then ignored) needs a proxy in front
  that frames a request by the other header, and `serve` has none (SSH and the container's
  port pass bytes on unread, and a browser sets neither header); CVE-2026-66753's response
  splitting (CR and LF taken into headers) needs request data put into a response header,
  and `serve` puts none. tiny_http_dh 0.12.4's fixes for them are not carried over: they
  leave `Content-Length` as it was (a list, or two that differ, still smuggle a request),
  check one `Transfer-Encoding` line of several, and refuse a tab HTTP allows in a value.
  A proxy in front of `serve`, for the authentication any wider exposure needs, needs
  tiny_http's framing made strict first. The page's files carry ETags (length and
  modification time) and come back as an empty 304 when unchanged, for metered lines; a 304
  has no Content-Type, since caches take its headers into the response they keep.
