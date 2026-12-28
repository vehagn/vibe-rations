# Notes on the web page: its look, views and pictures, threads, rendering, and its tests

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **The page's tests pause a run at a step, and its requests to a run server give up**
  (2026-12-23, Vegard's "Fix unreliable tests"; the `web-app` skill, the solver's
  messages and "remote.js doesn't cry wolf"). Three faults behind CI's `web` job failing on
  trees that changed nothing of the page. (1) **A pause that came after the run's end.**
  The tests paused with Run, `waitStep(n)`, then Run again as Pause; a watched run is paced
  to 8 s, and where the page was slow the run ended between the two clicks, so the second
  ran it again: CI's statuses read "Running, Done, Setting up, Ready to run, Running,
  Done" (robust.test's 2D planes, box.test's 3D slices, look.test's replay controls).
  Slowed six times (CDP's `Emulation.setCPUThrottlingRate`), the old way failed 3 of 3
  with exactly those statuses on explosion-2d at step 300, and `lib.runTo` paused there 3
  of 3. Now the browser's solver pauses itself: `run` may carry `until`, the scheduler
  takes no step past it and says the run paused (`state` without `done`), `?debug`'s
  `window.__vr.pauseAt(n)` makes the next Run carry it, once, and `lib.runTo(page, n)`
  presses Run (or what it is given) and waits for "Paused" at step `n`; `openPage` gives
  every page `?debug`. **Pause with `runTo`.** A test that must press Pause itself
  (Space, the run bar, a run server's runs, which ignore `until`) does it early in a run
  long enough to wait: a server doesn't pace runs, and the explosion example's 534 steps
  are over in seconds, so those tests run `long`. (2) **A request nobody answers.** The
  two tests that routed the run's requests to fail and then unrouted them while requests
  flowed stopped four times in CI at "Reconnecting…" for a minute. Not reproduced: both
  passed 40 runs of 40 beside three busy loops, and a probe that routed and unrouted 1,600
  times while a page fetched left no request unsettled; by Playwright's code (1.63), a
  request paused just as `page.unroute` turns interception off is never let go, which
  would be it, unproven. But the page had the gap it would show: remote.js's fetches had no
  time limit and its frames go one after the other, so one request neither answered nor
  refused (a tunnel that died between polls) held it for good: given one such picture
  request in Chromium, the old page sat at "Running", step 0, past the test's 40 s. Now a
  request that follows a run waits `PATIENCE_MS` (20 s) for the start of an answer and then
  counts as a lost connection (`call`'s `patience`): "Reconnecting…", tried again. Only the
  headers are waited for with a limit, so a large picture over a slow line still comes.
  The tests route from before the page loads and only turn the cut on and off
  (`cuttable` in server.test.mjs), and one holds a picture request unanswered and sees
  the page carry on. (3) **A look taken after the run was over.** At 1100 × 800 the gather
  is 35% on the first screen while the autoplayed run plays and 18% once it is done or
  paused, the replay's controls then under the section; look.test measured it a request at
  a time and found 23% in CI twice. It now measures in one look in the page
  (`lib.waitUntil` resolves to what its predicate returned): on a page slowed six times
  the old way read 18%, the new 35%. **Measure a page that moves in one look, or pause it
  with `runTo` first.** The whole suite passed here six times of six (the last three
  with every change), five of them beside three busy loops.

- **The page's look, refreshed** (2026-12-22, Vegard's "the frontend needs a refresher"; the
  `web-app` skill, "Layout beside the controls"). The page had grown a feature at a time,
  and looking at every tab at 1280 × 800, 1440 × 900 and a 412 px phone, light and dark,
  found: (1) **on a laptop the tabs opened below the fold**, the example's description and
  its "Look for" box filling the sidebar's first screen (the Settings tab at 563 px, its
  first group ending at 837 of 800). From 1200 px across, where the gather is beside the
  section, "Look for" is now under the picture it is about, whole (`#section-look`,
  `#section-look-rest`), and the sidebar's copy steps aside: the tabs at 399 px, Grid ending
  at 633. Between 861 and 1199 px the gather is under the section and the whole would push
  it off the first screen (7% of it shown at 1100 × 800, where the test asks 30%), so there
  the sidebar keeps it, as on a phone. (2) **The Settings and FWI tabs take 440 px from 1100
  px across**, as the Plan tab already did, beside a window of nothing under the pictures: a
  grid field 131 px wide where it was 84, the editor 410 where it was 290; the Run tab keeps
  320 (400 from 1600), so the pictures stay large while watching. (3) **On the FWI tab the
  inversion's pictures come first** (CSS `order` and grid rows under `main[data-tab="fwi"]`,
  which `showTab` sets), above a section of the starting model, and from 1200 px its misfit
  chart sits beside its model, 240 px tall, rather than 200 px across the whole width under
  it. (4) **The switches are in the page's font**: monospace was kept for symbols (vx, xz)
  and `.words` for words, but the Picture, Show and gather switches were words in monospace,
  and "Slices + |v|" wrapped onto two lines in a laptop's sidebar. Checks' labels likewise.
  (5) **Fields, selects, buttons and switches are 32 px tall** with a mouse (they were
  28–34), and under a finger what the coarse pointer's rules give, as before. (6) **The
  Settings tab's groups are headed and ruled off**, not boxes inside the tab's box: the
  legend floats, so the rule runs whole above it, and the fields gain the 22 px the
  fieldset's border and padding took. (7) The favicon's wave beside the name. (8) **A narrow
  axis keeps two ticks at least** (plot.js's `ticks`): the gather at 290 px had "0" alone
  under its offsets, the step of 500 m for −420 to 420 leaving one; it takes the next
  shorter step. (9) **The layout by tab reads `main`'s `data-tab`, never the tabs through
  `:has()`**: keyed first on `main:has(#tab-fwi[aria-selected="true"])`, every style
  recalculation took 4.5 times as long in Chromium while a run drew (1.44 s against 0.32 s
  over the first example's run, as many of them), the page looking and behaving the same;
  and CI's runners, the suite taking 418 and 473 s where main's took 331, clicked Pause
  after the first example's paced run had ended, in up to four tests at once. The Plan tab's
  440 px, under `:has(.tab-panel[data-panel="plan"]:not([hidden]))`, cost little; read from
  `data-tab` the whole run's recalculations take 0.13–0.15 s. Measure a selector's cost over
  a run with the DevTools protocol's `Performance.getMetrics` (`RecalcStyleDuration`), not
  by eye. 342 of 343 page tests passed before and after (one skipped), in Inter and in CI's
  DejaVu Sans; four changed on purpose (the "Look for" place, the sidebar's 440 px, the
  misfit chart moving from beside the model to under it as the window narrows, which made it
  wider, not narrower).

- **An Add pressed from the keyboard stays in view** (M7, its verification, 2026-12-18; the
  `web-app` skill, "The focus after a removal"). Add keeps the focus, so pressed again it
  adds another, and its entry goes in above it; reached by Tab, which leaves it at the
  window's foot, it was pushed out of sight with its ring at 1280 × 900: 142 px by a line's
  card, 230 by a stage's, 216 by a snapshot's, 98 by a layer's. The browser doesn't follow
  a focused element that moves, so form.js's `keepAddInView` scrolls it back
  (`block: "nearest"`, the page's scroll-padding keeping it off the sticky bars: on a phone
  it stops at the bottom bar's edge, 839 of 915 px), rather than moving the focus into the
  new entry, whose fields are a Shift+Tab away. It runs from `showAccuracy`, last after a
  fill and again after a plan: the points' table is shown only after its rows are filled,
  and the badge above can change its lines when a plan comes.

- **Threads by the run's size** (decision D13; `threads` in `web/src/lib.rs`,
  `solver::tasks`, `threadsFor` in app.js; the log's "The browser's threads by the run's
  size", 2026-12-09; the `web-app` skill). A step is shared out a band at a time, and in the
  browser a band's hand-over between WebAssembly's threads costs about as much as tens of
  thousands of nodes' updates: in headless Chromium on 4 cores the 2D examples (2.5–20
  thousand nodes) ran 3–10 times slower on 4 threads than on one, 3D grids of 30–52 thousand
  no faster, and from 77 thousand (2D) and 153 thousand (3D) up the threads won. So a run
  under 65,536 nodes takes one thread and the single-threaded build, a larger one
  min(cores, the step's tasks, nodes / 16,384), and the page starts its worker again when
  that changes, posting the set-up to it at once (a worker keeps what comes before it is
  ready). Not "2D on one thread", as the roadmap had it: a 2D grid of 1.23 M nodes ran 3.7
  times faster on 4 threads. The per-thread cap is for machines with many cores and wasn't
  measured on one; `web/e2e/speeds.mjs` measures a machine. When the bands or the 2D blocks
  change, `solver::tasks` follows by itself, but the limits may not. The browser's inversion
  has a worker of its own, started for each inversion on the threads its start wants
  (`startInverter` in app.js): a unit of it is one call into WebAssembly that its worker
  hears nothing during, seconds to minutes, which held the run's messages up while they
  shared one. One still runs at a time, and a set-up ends the inversion at once.

- **The picture as a PNG and the replay as a WebM** (`web/www/export.js`, 2026-12-09; the
  `web-app` skill). The section is drawn again for the PNG at twice the screen's pixels at
  least, so **a section's canvas takes its pixel ratio from plot.js's `pixelRatio()`**,
  which `atRatio(r, draw)` sets while an export draws: a new canvas or picture that read
  `window.devicePixelRatio` itself would come out blurred in the file. The title, scales and
  key, HTML on the page, are drawn around it from what the page shows (the tick spans, the
  key's items), not worked out again, so the file says what the screen says. The WebM is a
  canvas off the page recorded with `captureStream(0)` and a `requestFrame()` per picture,
  which headless Chromium does (VP9), so the browser tests check a real file.

- **The energy sparkline** (`web/www/energy.js`, 2026-12-09; the `web-app` skill). The page
  plots each frame's largest velocity anywhere (`View::peak`; a server's as `X-Peak` on the
  pictures it sends, so its run status is untouched) and flags a run whose peak, once every
  source is quiet (`info.sources_until`, `Wavelet::quiet_after`), passes 10 times the largest
  while they acted or 30 times the quietest since. Things that mattered: (1) **the limits come
  from runs, not guesses**: over every example and fixture the cloud can run the largest rise
  from the quietest was 1.76 (LOH.1, a wave into its soft layer), and the CPML instability along a free surface
  (`web/e2e/fixtures/blows-up-2d.toml`) passes 30 at 10.5 s of the 132 s it takes to stop the
  solver; Marmousi2's files weren't there to try. (2) Nothing is judged without the sources'
  end: a source's own rise looks like growth. (3) The plot runs from 1e-6 of the sources'
  largest peak, not of the run's: a blow-up's 10³² would otherwise push all before it off
  the bottom. Infinite peaks are left out; the solver's "blew up" error flags those.

- **The model view** (the section's Picture: Wavefield, Model, Both; `web/www/model-view.js`,
  2026-12-09; the `web-app` skill). The solver sends vs and ρ with vp under each section
  (`view::Underlay`), and the page draws the model in viridis over the whole model's range
  and outlines the interfaces it finds in them. Things that mattered: (1) **interfaces from
  the nodes, not the configuration**: a line goes between two nodes whose jump (the largest
  of vp's, vs's and ρ's over their ranges) is at least 2% and larger than the jumps beside it
  along the same row or column, so it is where the grid has the interface, a staircase on a
  dip, and a band-limited interface's side lobes, a smooth gradient or a cell-averaged node
  give one line or none. Files and spheres need no code of their own. (2) The model goes
  through the wavefield's shader with a `centre` (0 for a wavefield, so its pictures are the
  same bits) and a linear scale in `lut("model")`, 256 colours of `image::sequential`, which
  is within 2 of 255 of `sequential_rgba`'s; the CPU's fallback is `view::colour_model`, an
  inversion's model picture exactly. (3) A water-on-rock-like contrast (compliance ratio
  above 3.7) is cell-averaged, and the averaged node's two jumps aren't equal (vp from
  averaged moduli isn't vp's mean), so the line falls on whichever is larger: half a node
  either side of an interface on a node.

- **|v| in the volume** (the 3D view's Show, 2026-12-07; the `web-app` skill). The solver
  sends the particle speed over the whole grid as a byte a block (`View::volume`, the
  server's `volume?blocks=`), and the box marches each pixel's ray through it as a 3D texture,
  in front of the slices or alone. Things that mattered: (1) **each block's largest |v|, not
  a value per block**: a stride of 2–4 nodes would alias a wavefront a few nodes thick, and
  the largest keeps it whole. (2) Bytes on a square-root scale from the largest |v| keep
  $1.5 \times 10^{-5}$ of it, and the page lifts them by √(max / clip), so the gain applies
  without asking. (3) **Opacity per length ∝ (|v| / clip)²**: with |v| / clip the waves'
  trailing motion filled the sphere and hid the fronts; squared, the fronts show as nested
  shells and the slices through them. (4) A ray stops at the first slice it meets, worked out
  from the slices' planes in the shader, so the volume needs no second depth pass. (5) Its
  working memory (10 MiB at most) is bounded whatever the grid, so it sits in the browser's
  margin for pictures rather than in the plan. Making it takes 8 ms for 6 M nodes on 4
  cores; drawing 128³ blocks takes about 200 ms in SwiftShader, so the browser tests draw it
  only a few times.

- **The page shows a 3D run in 3D** (the first of M5's views, 2026-12-07; the `web-app`
  skill). Plane "3D": the three sections through one node (`View.at`) as slices in a box the
  page turns, drawn with WebGL2 and a depth buffer (`GlBox`, `box.js`). The solver sends three
  sections a frame and the largest of their clips, which they share, so a colour is one value
  across the box; nothing new in Rust or in the server's API: the worker calls `sectionValues`
  three times, remote.js asks for three sections one request at a time. Things that mattered:
  (1) **parallel projection**, so ticks are even along an edge and a click's ray is one line
  (`pick`); the scale fits the box at the camera's elevation whatever its azimuth, so turning
  round never zooms, where fitting the sphere round it left the explosion example's box about
  a quarter smaller. (2) The axes go along the box's outline, the edge lowest on the screen
  for x and y and leftmost for depth, names along their edges, a label that would touch
  another left out; `look.test.mjs` turns the box through ten views on a laptop and a phone
  and finds none touching or off the canvas. (3) A frame sends only the models the last frame
  didn't show (`underlays`), and the page keeps eight, since a 3D view shows three and moving
  one slice changes one. (4) The camera is the page's, like the gain: turning posts nothing,
  and a slice's values go to the GPU only when they change. (5) Marks behind a slice are drawn
  faint, not hidden. No CPU fallback for the box: without WebGL2 the option isn't offered.

- **The page draws the solver's values** (M4 of the web GUI's roadmap, 2026-12-07; the
  `web-app` skill). The solver, in the worker or on a server, sends a section's values on its
  nodes (`View::section_values`), the model under it once per plane and position
  (`View::underlay`) and the traces (`View::traces`; the server's `?format=f32`, a gather's
  `from` the first sample a client lacks), and the page colours them: WebGL2 at the screen's
  resolution, or the solver's own colouring (`view::colour_section`) on the page's thread
  where WebGL2 isn't (`?gl=0`). Gain, colour map and the gather's scaling are the page's, so
  they change nothing in the solver and recolour the replay rather than end it. Things that
  mattered: (1) **reading a section by rows** (`snapshot::node_values`): a receiver's operator
  per node took 4.8 ms for 200 × 150 nodes, weights once per row and column 0.23 ms, the same
  bits. (2) The GPU draws on a canvas off the page, copied under plot.js's axes into the one
  2D `#section`, so the page's tests still read its pixels and drawn text (not the roadmap's
  custom element). The shader rounds as Rust rounds, and headless Chromium runs it through
  SwiftShader: the CPU's picture at the run's end is within 2/255 of the GPU's on average.
  (3) A redraw's flag is cleared after the tick it waits on, not before: with frames now
  synchronous, views that came in during the wait drew a second, identical frame.
  (4) **The page's traces are the command line's bit for bit** (`views.test.mjs`'s golden
  test, one thread: SIMD128 against AVX2, 0 apart in every component of `tiny.toml` and of
  `golden.toml`, a 3D run with a free surface, layers meeting between nodes, an explosion and
  a force and receivers between nodes); the test allows 1e-7 of each component's peak
  (decision D6). Not 1e-6: a build with fused multiply-adds (`--fma`, through
  `VIBE_RATIONS_BIN`) moves `tiny.toml`'s vz by only 3.9e-7, so vz alone at 1e-6 passed it;
  at 1e-7 every component of `golden.toml` fails it (2.7e-7 to 4.6e-6). (5) The gather's offsets run towards +x (or +y), as the section's axes
  do, whichever end the receivers are listed from; receivers not evenly along one line keep
  their numbers. (6) Under AGC the precursors before the first arrival filled the gather at
  full colour: the RMS is floored at 1e-2 of the largest trace's.

- **The page's tests** (`just web-test`, `just web-e2e`, `web/test/`, `web/e2e/`; the
  `web-app` skill, 2026-11-28) need Node 22 and Playwright with its Chromium, which the dev
  container hasn't got: the one exception to building everything there.
  `web/e2e/server.test.mjs`, `runs.test.mjs` and `before-run.test.mjs` also need
  `target/release/vibe-rations` (`cargo build --release`) for `serve`, and
  `views.test.mjs`'s golden test for `run`; each skips without it, and CI's web job builds
  it. They were written in a cloud container and run in CI (the `web` job) on every change
  to the page or the solver;
  on the Mac, let CI run them or install Node and Playwright on the host (the `web-app`
  skill has the commands). Adding them to `.devcontainer/Containerfile` (Node by version and
  checksum, Playwright pinned, and `playwright install --with-deps chromium`, some hundreds
  of MB) would end the exception; it waits for a machine with a Docker daemon to build and
  check the image on. What the harness has to guard against, each seen once: a wait that
  ignores the page's errors only times out, a minute later, without the cause (every wait
  now gives up at the first error or message in `#error`, and a failure lists what the page
  ran into); a check that looks for a prefix passes on the wrong line; a server left
  listening after a failed `before()` keeps `node --test` running for ever (hence one
  resource at a time, `--test-force-exit`, and the job's timeout); a recipe that runs
  node under `sh` leaves the tests and Chromium running when `just` alone is signalled
  (hence `exec node`); and **a check of a paused picture must hold whichever step the pause
  falls on**, since a busy runner lands it late (2026-12-12: three tests asked that a light
  picture's mean luminance be above 0.65, which it is only before step 192 of the first
  example's 927 and from 754, 0.36 at its lowest, and failed in CI now and then with 0.48
  to 0.52; they now ask it of the picture's lightest hundredth, `lib.lightestLuminance`,
  0.82 at least in the light map and 0.39 at most in the dark one over the whole run).
  Before blaming a runner for such a failure, pause late on purpose: asking for step 300
  failed all three at once. Since 2026-12-23 the tests pause with `lib.runTo`, on the step
  they name (the note "The page's tests pause a run at a step").

- **Threads in the browser** need four things, each of which failed once: (1) a std built
  with atomics: nightly `-Z build-std=panic_abort,std`, pinned in `web/build.sh`, the three
  Containerfiles and `ci.yaml` (`just lint` checks they agree); (2) explicit linker flags
  for an imported, shared memory and the TLS exports
  (`--shared-memory --import-memory --max-memory --export=__wasm_init_tls …`).
  rustc doesn't add them, and without them initThreadPool fails with "Memory could not be
  cloned"; (3) wasm-bindgen-rayon's worker helper imports `'../../..'`, which only bundlers
  resolve, so `build.sh` rewrites it to the module file; (4) a cross-origin-isolated page
  (COOP/COEP in `web/sws.toml`). Without isolation the page falls back to the
  single-threaded build.

- **Browser speeds** (order 4): 51 Mcell/s on one thread with SIMD128 (about native per core),
  234 Mcell/s on 10 threads. The built-in browser pane runs as a background page while it
  is hidden and gets throttled (down to 6–7 Mcell/s), so only measure speed with it visible.

- **Web rendering:** sections are interpolated (bilinear, on values) before colouring, up to
  ~600 px by the solver and at every screen pixel by the page's shader since M4, because
  interpolating colours left dotted white zero crossings. The colour
  scale never drops below 20% of the largest it has had this run, so the picture fades as
  energy leaves instead of blowing up the residue (at 5%, under the square root, the 2D
  explosion's residue drew as pastel blotches looking like a wavefield), nor below 1e-4 of the
  field's largest value anywhere on the grid, so a plane the wave hasn't reached (layered's
  surface, a kilometre above its source) draws blank rather than its stencil precursors and
  round-off, 20–40 orders of magnitude down, at full colour (`view.rs`, `CLIP_MEMORY`,
  `CLIP_OF_THE_GRID`). Drawing a section costs ~2 ms. **Small
  runs are paced** (`scheduler.js`, 2026-11-29): watched, a run takes at least 8 s
  (`PACE_MS`), 60 pictures a second at most, since `explosion-2d.toml`'s steps (1,236 then) were
  over in four 50 ms chunks. The pace is time's: each picture takes the run's share of `PACE_MS`
  for the time the one before took, so a run that would take longer by itself isn't slowed. A
  fixed 480 pictures at first added their drawing 480 times, and doubled layered-2d's 9.6 s
  and Marmousi2 2D's 11.3 s (the M2 review). The speed then reads "paced to watch", and with
  live pictures off nothing is paced. A run just over the pace by itself (layered-2d,
  Marmousi2 2D: 11 and 12 s, paced or not) has the odd picture whose chunk comes in under
  the pace, so "paced to watch" flashed for that one picture, 2 to 8 times a run (M2's
  verification): a frame now says `paced` once `PACED_RUN` (3) pictures in a row were, and
  no longer once as many weren't, while the pace itself still applies picture by picture;
  stopped (paused or done), the speed line says nothing is paced. **Colour
  maps** (`image::Map`, 2026-11-29): the page and the server draw in `classic`, `dark` or
  `grey`, 256-entry tables, with the model blended under the wavefield as a change of
  lightness fading with the colour (`section_rgba_mapped`) rather than multiplied into every
  channel: the product made a dark map muddy (its zero went black and every colour dimmed
  over fast rock and in the layers). The command line's PNGs keep the exact blue-white-red
  times the shade, bit for bit (`section_rgba`, `gather_rgba`;
  `the_command_lines_pictures_stay_as_they_were` pins them by pixel hashes): change those
  functions only on purpose, and update the hashes in the same commit, saying why. **The
  replay** (`replay.js`, 2026-11-29) keeps the run's sections, about 256 MB, thinned to every
  other one when full so the whole run stays covered; since M4 they are values, coloured when
  shown, so a change of gain or colour map recolours them and only a change of field, plane
  or position starts it afresh, which is why frames carry the view they are of. **The page's look is measured, not eyed** (`web/e2e/look.test.mjs`, the M2 review,
  2026-12-01): positions come from `getBoundingClientRect`, texts and marks from a log of what
  each canvas drew (an init script over `fillText` and `fill`), colours from its pixels, and
  WCAG's ratios are computed: the replay under the scale, the paused play button off the
  picture, the marks' and the play button's contrast, one unit per axis and no label touching
  another, the gather on a laptop's first screen (beside the section from 1200 px across;
  narrower, the section takes at most 52% of the window's height beside the sidebar), a
  phone's lines and touch targets. When the page's look
  changes on purpose, change or add a check there.

- **`web/dist` is emptied, not deleted**, on each build: `just serve` bind-mounts it, and a
  mount of a deleted directory serves 404s until the server restarts.
