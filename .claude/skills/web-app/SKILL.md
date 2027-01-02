---
name: web-app
description: Change, build, test or deploy the vibe-rations web app - the solver compiled to WebAssembly and run in the visitor's browser, single- or multithreaded, served as static files from a container in Kubernetes. Use for anything under web/, deploy/ or the web image workflow.
---

# The web app

The visitor's browser does all the computing; the server only serves files. The solver runs
in a module Web Worker (`web/www/worker.js`), which steps it in ~50 ms chunks and posts back
ImageBitmaps of the section and the gather; when it steps is `scheduler.js`'s, which needs
no WebAssembly, so Node tests it. The page (`app.js`) draws them with axes and handles the
controls. Served by `vibe-rations serve` instead (the `remote-runs` skill), the
page can also use that server's solver through `remote.js`, which answers the same messages:
it shows a configuration as planned on the page (`planned` in config.js, B3) with nothing
set up there, and the first Run makes its run on the server; the values come from
`src/view.rs` either way (or, before Run, from `web/src/planned.rs`, held to it bit for bit),
and the page colours them (`field-view.js`).
remote.js asks the server that served the page only, by relative URLs: the server refuses a
change whose Origin is another page's, and any request addressed to a name it isn't
reached by (`server::guard`, the `remote-runs` skill), so the page can't drive a server from
elsewhere. It knows a run server served it from `mode.json` beside it (`served`): the run
server answers `{"server": true}` itself, and a static host serves the `{"server": false}`
that `web/build.sh` writes; anything else is a static host too. Only then does it ask
`/api/info`, so a static page's console has no 404. The page and the server that serves it
are built together (the solver's image), so neither needs to read the other's older ways.

The configuration's text (`#editor`) is the source of truth. The **Settings** tab's form
reads it and writes into it through `web/src/settings/` (`toml_edit`, so comments and
layout survive), loaded on the page's own thread from the single-threaded `pkg/` whichever
solver runs; edits show an Apply/Revert bar until applied. The **FWI** tab runs an inversion
of synthetic data (`view::InversionView`): the configuration's model is the start, a true
model in TOML makes the observed traces, and `settings::synthetic` pins one time step,
`pml_vp_max` and `optimised_for` for both. The **Plan** tab (`plan.js`) plans the
configuration as it is edited, setting nothing up (any size): its accuracy, memory on each
machine, time on one, disk; and the steps that run it (and the inversion) without the page,
for the way and place chosen, with their files.

```
web/src/lib.rs       Simulator → View, Inverter → InversionView (wasm-bindgen; tested natively);
                     plan(toml, ModelFiles) → memory::preview's JSON, allocating nothing;
                     Planned, Planning (its survey a few depths at a time) → planned.rs
web/src/planned.rs   a run planned before it is set up: its info, the model under a plane
                     and its traces before the first step, as a set-up's View gives them
web/src/settings/    the TOML read and edited, a module each, with its tests: form.rs (the
                     form's settings, edits, config_error), commands.rs (the commands that
                     run it elsewhere), transforms.rs (the inversion's pair of
                     configurations, the forward part without [inversion], one
                     configuration's [inversion] put into another (Revert), the switch to
                     2D and back (to_2d, to_3d, truth_across), what its first comments say
                     (describe)), profiles.rs (the machines a run is planned for),
                     estimate.rs (how long it takes on each, estimate_time), bundle.rs (a
                     run to take away); mod.rs re-exports them
web/www/             index.html, app.js (wiring), worker.js (loads the WebAssembly),
                     files.js (model files: the visitor's, or fetched once each),
                     scheduler.js (the worker's loops and handlers), remote.js, config.js
                     (settings on the main thread), form.js (the Settings tab, the FWI
                     tab's fields), help.js (a field's ⓘ help), editor.js (Copy link, a
                     link's configuration opened), share.js (a configuration in the
                     page's address), accuracy.js (how well the grid samples the waves, the
                     Plan and Settings tabs' one rule), plan.js (the Plan tab),
                     fwi.js, plot.js,
                     protocol.js (the messages, as JSDoc types), field-view.js (sections
                     coloured on the GPU, or the CPU, and the 3D view's box on the GPU),
                     box.js (the box's geometry: camera, projection, axes, picking),
                     gather.js (the gather drawn on the page), replay.js (the run's
                     sections, to scrub back through), model-view.js (the model view),
                     energy.js (the energy sparkline), export.js (the picture's PNG and
                     the replay's WebM), util.js, style.css (no bundler, no npm)
web/build.sh         → web/dist: pkg/ (1 thread), pkg-threads/ (rayon on workers), page, examples
web/sws.toml         static-web-server: COOP/COEP headers, no-cache, /health
web/e2e/             serve.mjs (sws.toml's headers on node:http), lib.mjs, smoke.test.mjs,
                     look.test.mjs, robust.test.mjs, server.test.mjs, runs.test.mjs,
                     before-run.test.mjs,
                     views.test.mjs, box.test.mjs, model.test.mjs, energy.test.mjs,
                     export.test.mjs, move.test.mjs, a11y.test.mjs, form.test.mjs and
                     editor.test.mjs (Playwright), speeds.mjs
                     (speeds by thread count, a script, not a test),
                     fixtures/, out/ (screenshots, ignored)
web/test/            Node unit tests: util.js, plot.js's axes, scheduler.js with fake solvers,
                     remote.js's retries, replay.js's budget, gather.js's layout and scaling,
                     files.js's cache and the names it fetches, model-view.js, energy.js,
                     accuracy.js's rule and words, share.js's links (round trips, garbage
                     and a bomb refused), and the wasm's wrappers through
                     web/dist/pkg
```

## Build, serve, look

```bash
just in web        # in the dev container: both WebAssembly builds, wasm-opt, web/dist
just serve         # on the host: the production server on http://localhost:8088
node web/e2e/serve.mjs --port 8088   # the same headers without Docker (--plain: without COOP/COEP)
```

`build.sh` warns when wasm-opt is missing and builds anyway: the page works, only larger.
Don't install an old binaryen to silence it (Ubuntu 24.04's apt has 108): its output fails
in the browser with a `WebAssembly.Table.set` externref error.

Open the page with the built-in browser (`.claude/launch.json` has a `web` entry for
`preview_start`, `web-node` for serve.mjs where there's no Docker, `web-serve` for
`vibe-rations serve` with the page where cargo builds into `./target` natively (a cloud or
CI container, after `cargo build --release`; the dev container builds Linux binaries into a
volume), `web-serve-mac` for the same from `out/mac/vibe-rations` on the Mac (after
`just in mac`), and `web-running` to attach when `just serve` is already up: its container
name is taken then). Don't `navigate` to it instead: on an origin it didn't open through
`launch.json` the pane blocks the solver's workers, and the page hangs on "Loading the
solver…". Check:

- served by `just serve`, the Compute switch and the Runs list are hidden (they belong to
  `vibe-rations serve`); served by it, the Runs list labels each run in words
  (`remote.js`'s `runLabel`: name, "FWI", "not started" (also for a run a restart
  interrupted before it started, which has no results), "running, 40%", "done", and
  "results only" for a run done or failed the server no longer holds live, words that fit
  the narrowest list beside a name of three letters), names cut short by
  measurement to fit the select (on a 360 px phone too, and again when it is resized), shows
  the run the page is on, and a finished run attached (one started: a run never started has
  no results; one a restart interrupted before anyone started it attaches ready to run, with
  no error, and Run sets it up again as this page's) shows `#server-run`: a note when it is
  results only, its output files as links (`GET …/outputs/PATH`) and **Delete this run…**,
  which asks first (`confirm`) and then sends `delete`, and leaves the focus on the list
  (hidden with the panel, its button would leave it on the page);
- the status line says "Solver ready" and **Threads** shows "1 of N" for the first example
  (a small run takes one thread: below) and the core count for a large 3D one ("1 (page not
  isolated)" when it isn't cross-origin isolated; a plain number with `?threads=N`);
- Run produces wavefronts in the section and a gather filling in; there are no console errors;
- a configuration error (e.g. a misspelt key) shows in the red box and disables Run;
- the memory line under the example follows the configuration as it is edited (its plan, on
  the page's own thread: `browserMemory(plan)` is what `Simulator.estimateMemory` gives; on
  the server the plan's `memory.run` against `/api/info`'s `available`), says why when the
  text can't be planned (`#memory-why`, the whole error), and a grid over its limit, the 4 GiB
  WebAssembly can address less 128 MiB for the program (e.g. `points = [801, 801, 535]`),
  turns it red and is refused on Apply, before anything is allocated (`setup`; the line and
  the refusal share `LIMIT` in `web/src/lib.rs`, and leave out a volume snapshot's copy,
  since the page writes no snapshots), and one just under it sets up in the threaded page
  too (set-up may free no grid-sized block: `docs/notes/project.md`, "Memory is counted");
- **Settings:** changing a control rewrites the TOML (comments kept), shows Apply/Revert
  (kept in view down the tab, with fields focused under it scrolled clear of it, and an
  error there a few lines high on a phone, a long quoted line scrolling in it rather than
  widening the page) and moves the memory line; an edit to `[inversion]` alone (the FWI
  tab's controls) shows none, since the run's `forwardPart` is
  unchanged, and Revert keeps it (`withInversionOf`); a TOML that doesn't parse, or none,
  disables the form with the reason; the 2D switch takes the FWI tab's true model along (the
  default for the one becomes the other's, one written by hand has its spheres moved across
  y as the sources are: `settings::truth_across`); a set-up that fails clears the picture (its title and
  scale too), the run's numbers and the downloads, and Revert sets the last configuration
  that worked up again, with its example and Command file name (with nothing ever set up
  there is no Revert); every field has a name in words and an ⓘ whose line opens and closes
  under it (Tab reaches it, Enter and Space toggle it, closed after a reload); an empty
  Courant fraction says its default under it, whole, and why that one; the Accuracy box says
  enough, just enough or too coarse with the points per shortest wavelength against what the
  order needs, as the Plan tab does, following each edit (dimmed while new model files
  come, 4.5:1 still in light and dark); each layer's and sphere's fields are a card in the sidebar and on a phone, named
  "Layer 2, vp (m/s)" and "Remove layer 2", renumbered when one above goes; each
  Mechanism shows its own fields, sized with the unit the wavelet gives (a Gaussian's
  "Final moment (N·m)"), and replaces the source's own in the TOML, the size kept (a
  fault as its tensor, to seven figures); a source with two, or none, says so; the
  receivers' lines and points are cards named "Line 1, from x (m)" and "Point 1, z (m)",
  with the count in all under them, Add a line and Add a point write theirs after those
  there (in an inversion, order/2 nodes clear of the layers, sphere-inversion's own line
  again, under the top layer too without a free surface), the last can't be removed and a count of 0 or 2.5 isn't written; each snapshot is
  a card ("Snapshot 1, at y (m)", the clip in the field's unit), a volume written as .npy
  alone with no "at", the last format and an interval of 0 refused; the side layers'
  damping and the surface's slope shown only with a free surface, Interfaces hidden for a
  model from files, and Results in emptied back to "out"; on a phone
  (coarse pointer) every control of the Settings and FWI tabs is 44 px across at least, and
  at 320 px none runs past the panel, with each mechanism;
- **FWI:** every field named in words with its ⓘ, as on the Settings tab, Invert for
  and the step factors offering qp and qs where the model attenuates (`data-loss`; shown
  too where the TOML holds them, so they can be taken out; their bounds stay in the
  TOML, as `inf` has no JSON), the Misfit
  select and each stage's offering every misfit a run takes (L2 waveform, Time shifts,
  Phase, Envelope, Wasserstein, Matching filter: config.rs's `MisfitKind`, which both
  selects in index.html and form.test.mjs's `MISFITS` must follow), the stages a
  card each ("Stage N, below (Hz)", "Remove stage N"), Add a lower stage putting one first
  at half the first one's corner (two from none, the iterations field hidden and the total
  said), the last taken out giving its iterations back, a stage's mutes said on its card
  and kept in the TOML; the rarer ones
  folded under Steps (with the step factors), Weights and illumination, Where the model may
  change (held fixed above and below) and Gradient runs (rebuilt, replayed or by machine,
  with what that is in words, `sayByMachine`'s where the model attenuates), the
  illumination's floor and the receivers' runs hidden
  while the gradient isn't divided by it, `[inversion.scale]` gone once every factor is 1
  again, and what a run refuses said in the memory line; Gradient, then
  Invert, on the explosion example with the default true model (a sphere): the stage line counts shots, the start and iterations, the history table and the
  misfit chart fill in (beside the inversion's picture from 1200 px across, under it
  narrower), and the inversion panel, first among the pictures while the FWI tab is open,
  draws the update, the true update, the model and −gradient for vp, vs, ρ (and 1/Qp, 1/Qs
  where the start or the truth attenuates, or the inversion inverts for them:
  `offerLosses`) on any plane (a 2D grid's x–z plane alone, with no position
  along y), with a scale like the section's (the map's bar, `ticks(clip, "linear")`, what red
  means; a model's viridis from its least to its largest value); Stop waits for the unit in
  progress;
- **Plan:** shown for every configuration, one too large for the browser too: Accuracy
  (points per wavelength against the minimum, `#plan-ppw`, a badge enough / just enough /
  too coarse; `#plan-dt` as a share of the stable step; `#plan-steps`; the waves; the grid),
  Memory (a bar per place, `data-place` browser, server, machine, gpu, red over its room;
  the browser's a forward run, said so under another way; the GPU's what the way chosen
  holds there, `gpu_device` of `memory`, `gradient` or `invert`, its note saying which
  (`onGpu`), none where the commands take the CPU: no GPU chosen, the dev container, a
  gradient rebuilt backwards, a gradient or inversion on a Mac), Time (`#plan-time-text`, on the profile chosen), Disk (what the way chosen
  writes, `written`: a forward run's files, once or per shot, a gradient's arrays besides,
  or the model an inversion ends with; and what comes back from another machine); the Run
  (mode: `offerModes` disables a way that can't run, saying why in its title, as the two
  that rebuild the forward wavefield where the model attenuates), Where (target), GPU
  (`#plan-gpu`: none, auto, cuda, opencl; hidden for the dev container), the CPU beside it
  (`#plan-cpu`, `invert --gpu --cpu`, shown for an inversion on a GPU), Machine (host) and
  Timed on (profile) choices (a row each on a phone, every option's text fitting its select) and the file and flags, kept in localStorage; the steps by
  group with Copy buttons (each named for its step, `aria-label` "Copy: …"), "by hand" on
  those a script leaves out, warnings under them, and
  Copy all as script (where the page may not write the clipboard, an origin that isn't
  secure, `util.copy` selects the step's command, or shows the script in `#script-text`,
  selected, and copies with `execCommand`); the run (and inversion) on the page's server to follow or fetch; the
  downloads give the configuration, and the inversion's start and truth;
- **Replay:** paused or done, the scrubber under the section goes back through the run (the
  stats, the progress bars, the run bar's time and a dashed line across the gather follow
  it), Loop plays it round, Run, Resume or Space (also once the scrubber has the focus) goes
  back live, and a new set-up or a change of view clears it;
- **Examples:** the list reads "Explosion 2D · 6.8 k nodes · 1.19 MiB" (sized after the
  first set-up), the Marmousi2 ones without memory until set up, and each example's "Look
  for" box says what to watch.
- **The editor:** Copy link (`#share-link`, under the configuration) puts it in the
  address as `#config=…` and copies it (or shows it in `#share-text`, selected, where the
  page may not write the clipboard), saying so in `#share-said` (on a run server's page,
  that opened there Run sets it up there; with model files, that a
  link can't
  carry them, naming them); the link opened in a new page has the same text, set up, under
  "Yours" as `shared.toml` (on a run server's page too, planned there, nothing asked of the
  server before Run; one the page can't plan, `planned()`'s `fallback`, not set up until
  Apply, the Apply bar saying "From a link, not set up yet", and hidden while `openShared`
  plans it to find out); a link that is damaged, isn't UTF-8 or unpacks past 1 MiB (a bomb) is
  refused in the red box, which stays after the example set up instead, and a link pasted
  over the page's own address opens without a reload; a text that doesn't read says why
  in `#editor-error` under it ("Line 22, column 1: unknown field `durationx`, …", a polite
  status) a second after the last key, the caret left where it is, and `#editor-show`
  (Show) selects the place, the editor scrolled to it; the line empties as the text reads;
- **Your files:** Open files… (`#open-button`, `#open-files`) or a drop anywhere (`#drop`
  over the page while files are dragged) takes a `.toml`, set up as an example is and listed
  under the select's "Yours" optgroup (`opened:<name>`), and `.npy` files, kept by the names
  the configuration gives them (by file name: `vp.npy` is the `…/vp.npy` it names; others are
  left, said in a line, `listNames`), with that configuration (`opened`'s `{text, files}`;
  `useFiles` makes them the page's and the worker's, `open` with `replace`); `#opened` lists
  them, and **Forget them** (`#forget-files`) drops them; a run set up (or being set up) that
  names one is set up again (`followFiles`), and one that failed for want of them is set up;
  a page's own example chosen again has its own files; nothing of theirs is fetched; the Plan
  tab's Download bundle (.zip) holds them;

Useful URLs: `?example=layered`, `?threads=1` (to compare speeds; any `?threads=N` overrides
the thread policy), `?autoplay=0`, `#config=…` (a configuration, as Copy link writes it;
it overrides `?example=`).

## Testing

Most of that list is automated, against the built page, where Node 22 or later and Playwright
are installed: CI, a cloud container, or a host where you choose to install them; not the dev
container, which has no Node (`docs/notes/page.md`, "The page's tests"):

```bash
just web-test      # Node unit tests: util.js, and the wasm's JSON through web/dist/pkg (seconds)
just web-e2e       # those, then the page in headless Chromium (about 1.5 min)
```

- `web/test/util.test.mjs` and `plot.test.mjs` import `web/www/util.js` and `plot.js`'s pure
  parts (formats, a list of names cut short, ticks, a gather's and a length's axes, the receivers' marks thinned) directly; `scheduler.test.mjs` drives
  `scheduler.js` with fake simulations and inversions (a freed one throws, as wasm-bindgen's
  do) and ticks it releases by hand, so a race is a deterministic test; `wasm.test.mjs` loads
  `web/dist/pkg` with `initSync` and pins what `readSettings`, `commands`, `forwardPart`,
  `withInversionOf`, `to2d`, `to3d`, `truthAcross`, `ticks`, `colourMaps`, `lut`, `describe`, `sizeOf`,
  `plan` (memory::Preview's keys, a grid past 32 bits of nodes, model files from bytes),
  `profiles` and `estimateTime` (their keys, `doubles`, `apple-gpu`, a time in s, min or h,
  a GPU inversion's notes and `--cpu`'s), `serverProfiles` (a server's CPU and card,
  timed by its runs or a guess, none from a server that says nothing of its machine),
  `importedSpeed` and `importedProfile` (the fixtures' files, refusals in words),
  `commands` (steps, --gpu over SSH,
  `invert --gpu=opencl`), `bundle` (its pieces, the model files left to the page; a zip's names, a
  model file missing),
  `Simulator.estimateMemory` (and `browserMemory`, the same from a plan) and a stepped `Simulator` (its sections and gathers in each
  colour map; its section's values and the model under them, which `colourSection` colours
  into the solver's own picture at any gain and in every map; its traces, the `.npy`
  download's values) hand JavaScript; `config.test.mjs` loads `web/dist/config.js` itself (its
  WebAssembly through a fetch of files): the model files copied in once and not decoded, a
  bundle growing the heap by nothing, and a trap (a billion receivers) said in words, the
  WebAssembly started afresh, planning and bundling after; `planned` from whole-grid files
  in pieces with the page's turns between, its info a `Planned`'s whole, the same text and
  files surveyed once, and a survey given up when told; `replay.test.mjs` checks the replay keeps its budget by
  thinning, still from the run's start to its newest section, and frees what it drops;
  `gather.test.mjs` checks the receivers' offsets along a line (either way along it, the
  source off it), their own order where they don't lie evenly along one, each scaling, AGC
  making a late weak arrival as large as an early strong one, and the colours by row.
- `web/e2e/smoke.test.mjs` (node:test) starts `serve.mjs` on a free port, isolated and
  `--plain`, and checks: "Ready to run" within 10 s; isolated, one thread and no
  `workerHelpers.js` worker for the 2D explosion, every core up to 26 and the threaded
  build's helpers for the 3D one (set up on a worker started again, with no "Solver ready"
  between), and none again back on the 2D one; "1 (page not isolated)" when not, 1 with
  `?threads=1` (the thread checks skip on one core, where they prove nothing); Run to step
  60 and Pause draws a wavefield; `fixtures/tiny.toml` (162 steps) runs to Done with a
  gather; a misspelt key shows `#error` and disables Run, and typed (not applied) shows in
  the memory line (`data-error`, the whole message in `#memory-why`); the Settings tab's dt
  starts from the edited configuration's planned step; the Plan tab lists
  `vibe-rations plan <file>` and `run <file>` here, the `--remote` form for a run server, and
  downloads the TOML; a paused run
  scrubbed back to step 0, resumed live, then done and scrubbed to its middle (a time between
  0 and the duration, the progress bars there too, another picture than the last), Loop
  moving, Reset clearing it; a change of field ending the replay, the play button back over
  the run; a change of gain or colour scheme recolouring the replay, which goes on (looping
  too); with Live pictures off a change of plane leaving the replay's sections as they were
  (title and plane), recoloured with the scheme; Space going on after a click on the
  scrubber, and opening a summary rather than pausing; the
  list of examples' sizes (the memory line's figure; Marmousi2 2D's once set up, opened
  first too) and the Look for box; the 3D explosion's inversion on a 241 × 241 × 81 grid (4.75 GiB;
  `lib.applyTooLarge`) offering the sphere-inversion
  example, which fits, on the screen the tab opens to and with Invert and Gradient disabled
  until it is loaded; the paused
  wavefield's colour scale has five ticks from ±clip through 0, its caption and key; no tab is wider
  than a 412 px phone; a fresh load plays the 2D explosion to Done by itself (within 30 s:
  room, not a speed), its speed "paced to watch" while it runs and "–" once done, and with
  reduced motion doesn't, the play button over the section
  starting it, nor opened hidden until it is seen; on a Pixel 7 the section's picture spans most of the width and the run bar's
  play button stays in view and plays and pauses; a
  dark page draws a dark section (mean luminance under 0.35; a light one's lightest
  hundredth over 0.65, since its mean depends on the step the pause falls on), its text
  colours at AA, and draws it again light when the scheme changes; the Theme list makes the
  page dark on a light system and light on a dark one, redraws the paused picture, outlasts a
  reload and the system's changes, and "auto" follows the system again;
  every example in `examples/index.json` sets up. Any page error,
  console error or failed request fails a test, none excepted unless a test allows it (it
  excepted the 404 for `/api/info`, which the page asked a static host before it read
  `mode.json`); a static host is asked `mode.json` and nothing under /api/, and any answer
  but a run server's (another page, `null`, a 404) is a static host's, with nothing said.
- `web/e2e/look.test.mjs` measures how the page looks rather than eyeing it: the replay's
  controls under the picture's scale and key, in no colour of the data's; the play button
  over the picture before the first step and off it (no opaque pixel under it) once paused,
  its disc 3:1 against the picture under it on a light page and a dark one (light there);
  the source's star 3:1 against a white picture and no light pixel around the receivers on a
  dark one, the key's marks at least 0.6 of their words' line and within 0.75 px of its
  middle (each in a view box around itself, `MARKER[kind].box`), its shades outlined at 3:1
  against the panel (light and dark), and on a phone receivers drawn at least 8 px apart; a 2D run's plane said in the
  View (`#plane-2d`) rather than offered, and its inversion's picture without planes across
  y or a position along y, titled "in 2D", its scale ticked; an inversion too large for the
  page said at the top of its tab, on the screen the tabs scroll to (1366 × 768, a phone); on
  a phone the subtitle and the gather's title on one line each, the scale's caption never
  broken inside "colour ∝ √|vz|", and sliders, Loop, check boxes' lines and summaries at least
  30 px tall, the Plan tab's selects, Copy buttons and flags and Open files… at least 32
  (`@media (pointer: coarse)` in style.css) (an init script logs what
  each canvas draws, `recordDrawing`: texts with their boxes, marks with their places); every
  axis of the examples' sections (2D, wider than 2 km, Marmousi2's, a 3D surface) and of the
  gather in one unit, given in its title (plot.js's `lengthAxis`: "depth (km)" over bare
  numbers, never "1000 m" beside "2 km"), the y title within 16 px of its widest label, and no
  label touching another, on a phone too; a first look's words (a subtitle that doesn't say
  3D over a 2D run, the title in words, the picture's time live and in the replay) and on a
  phone the first clause of "Look for" above the run bar; at 1440 × 900 and 1366 × 768, as
  the 2D explosion plays, the gather wholly on the first screen, beside the section and
  narrower than it, its axis "offset (m)"; at 1100 × 800, under it, at least 30% of it on
  the first screen (plot.js's `fitHeight` gives the section at most 52% of the window's
  height beside the sidebar, 65% on a phone, and the header's name and subtitle share a line
  there); at 1280 × 900 and 1920 × 1080, scrolled down to a sphere's fields, the section
  still wholly in the window, and scrolling with the page once the pictures are taller than
  it; a 440 px sidebar with the Settings tab open from 1100 px across; a sphere's numbers,
  there and on a phone, in two rows of four cells, each named and at least 56 px wide; and on
  a screen 1200 px across or more the whole of "Look for" under the picture, the sidebar's
  copy aside, so that on a 1280 × 800 laptop the Settings tab's first group starts on the
  first screen.
- `web/e2e/views.test.mjs` checks what the page draws from the solver's values (opened with
  `?debug`): at a device pixel ratio of 2 `#section` is `round(clientWidth × 2)` pixels wide,
  drawn by WebGL2, with at least 5 ticks on its scale; the gain and the colour scheme change
  its pixels and scale with nothing posted to the solver (`window.__vr.posted`); the pointer
  over it reads out where, the value and vp, and the readout leaves with it; with `?gl=0` the
  CPU's picture at the run's end is within 2/255 of the GPU's on average; the gather's
  wiggles, true amplitude's scale in m/s, a click on the middle column plotting "Receiver 13
  at offset 0 m: vz", all without asking the solver; and the golden test (decision D6):
  `tiny.toml` and `golden.toml` (3D: a free surface, layers meeting between nodes, an
  explosion and a force, receivers between nodes, vx, vy, vz and p) with `?threads=1` to Done,
  each component's `#download-traces` file against `vibe-rations run`'s natively (skipped
  without `target/release/vibe-rations`; `VIBE_RATIONS_BIN` names another build), within 1e-7
  of that component's peak; it has been bit for bit, 0 apart, and a build with `--fma` fails
  it (1.0e-6 to 4.6e-6).
- `web/e2e/plan.test.mjs` checks the Plan tab: Marmousi2's central part typed 1601 nodes
  across y (4.7 GiB, not applied) turns the memory line red yet shows its dt, steps and
  points per wavelength; the 2D explosion at 16.65 Hz, 3.46 points per wavelength, reads
  "3.46" beside "too coarse", not the 3.5 it falls short of; Over SSH with any GPU gives
  `--gpu` in `tmux new -d` (a saved
  `ssh-gpu` place reads so), and no place or mode gives a line with `--remote` and `--gpu`
  or `--shots`; on a GPU a gradient and an inversion step there too (`--gpu=cuda`,
  `invert --gpu --cpu`, the GPU bar's notes, a gradient's amount not a forward run's), a
  gradient rebuilt backwards on the CPU, a Mac's inversion on its CPU with no GPU bar, and
  the dev container without a GPU choice; no step says `--gpu` takes forward runs only; on a
  phone (412 px light, 360 px dark) the choices take a row each and every option fits; the time reads in s, min or
  h, never 60 min or more nor 90 s or more, and hours for a long run; Copy all as script
  (clipboard permissions) holds the script steps as lines and the by-hand ones as comments,
  each Copy button named for its step; and on `http://planbox.test` (no secure context) a
  Copy selects its command and Copy all as script shows the script selected, following the
  steps;
  a gradient's run is by hand, saying to name its traces, until Observed traces is typed,
  then scripted with `--observed` that, kept over a reload; on a Mac or in the dev container
  the example's steps name `examples/<file>`, here the file, and edited it is the file with
  where to put it said; a 3D run with live pictures off keeps this browser's speed (`vibe-rations.speed.<threads>`)
  for its profile, and what that key holds in another shape or out of range is as good as
  none (the page starts, plans and bundles, and measures); Import run.json…, reached by
  Tab from Timed on and opened by Enter (its file dialogs caught from before the page
  loads: one listened for just before the key was missed once), refuses
  `fixtures/speeds/old/run.json` (no speed) and `broken/run.json` (cut short) in words and
  keeps nothing, takes `run.json` (the solver's, for tiny.toml) as "Measured (run.json, 4
  threads)", chosen, timing the run at its 35 Mcell/s, bundled, kept over a reload, then
  `gradient.json` in its place, its name fitting a phone's select, and Forget it drops it;
  a kept record that is no run's speed is as good as none; the choices outlast a reload; on a phone, light and dark, the tab fits
  the width and its words keep 4.5:1 against what is behind them; Marmousi2 2D typed over
  the 2D explosion, its model files 3 s late, shows the plan before dimmed and "planning"
  until they come; the Disk card's total,
  rows and fetch line follow run, shots, gradient and invert, the browser's bar says "(a
  forward run)" under an inversion, a GPU's bar is offered but on a Mac or in the dev
  container, and each machine's name fits its select; Download bundle (.zip) of
  Marmousi2's central part over SSH holds the TOML, `marmousi2/25m-central/*.npy` (the
  served bytes), run.sh (its tmux line) and README.md, read back by its central directory;
  Marmousi2 2D opened as your own (its files under `mine/`, picked by file name) sets up
  without fetching them and bundles them; dropped (synthetic `DragEvent`s), the TOML alone
  says to open its files (404, allowed), and its files dropped after set it up; a vp.npy
  twice as fast opened over Marmousi2 2D sets it up again at the plan's time step, the
  example chosen again has its own, and a file that isn't an .npy fails the set-up until
  Forget them; 150 .npy files it doesn't name are left, said as five and "145 more".
- `web/e2e/limit.test.mjs` runs only with `WEB_E2E_HEAVY=1` (it takes 4 GiB in one
  browser, too much beside the other tests on CI's runners): the threaded page sets up and
  steps a run 7 MB under the limit, and refuses one 3 MB over it. Run it after a change to
  set-up or to `LIMIT`.
- `web/e2e/form.test.mjs` checks the Settings form (M7, the form's half): every input,
  select and button of the Settings and FWI tabs named in Playwright's accessibility
  snapshot, with three layers and a sphere, each table field "Layer N, <column>" and each
  remove button "Remove layer N", a card's names (`::before`) in its fields' names, each
  table and the grid's group called by the name shown above it (no id given twice: the
  points' table was once "Nodes", its `aria-labelledby` finding the grid's span first), and
  the names and values right after the first layer is removed; every field's ⓘ named "About …",
  closed at first, reached by Tab after the time step's choice, opened by Enter and closed
  by Space, and the Courant fraction described by its default and then its help, a check
  box, a group's field and the layers' table by theirs (Chromium's own description, through
  the DevTools protocol's `Accessibility.getPartialAXTree`), still open after an edit, and
  opening while the form is disabled; the FWI tab's fields named in words, each with its
  ⓘ, its controls described by it (a folded one too, and the true model), the first
  step's change written into `[inversion]`, the illumination's floor hidden without the
  illumination, and the unknowns growing in the memory line once nothing is held fixed;
  the depth held fixed below halving the unknowns, "By machine" planning as "Rebuilt" and
  "Replayed" without the band, the receivers' runs a part of the memory, a step factor in
  `[inversion.scale]` after `[inversion]` and the table gone when emptied, and one
  iteration with the receivers' runs, without and with vs's factor 0.3 each another step
  from the same start; the stages: Add a lower stage writing two from none (below 6 Hz,
  then as recorded) and the inversion running them ("iteration 1 of 2, stage 1 of 2 (below
  6 Hz, l2)", the start of stage 2, iteration 2 of 2), a stage's own misfit and back, a
  third put in first below 3 Hz, a mute moving with its stage, and the last stage taken out
  giving `iterations` back; the misfits: both selects offering `MisfitKind`'s six, the
  first stages of `examples/marmousi2/long-offset-1km-{envelope,wasserstein,awi}.toml` put
  in sphere-inversion reading back as written (a blank select before), an `[inversion]`'s
  `wasserstein` too, each of the three written into `[inversion]` and into a stage, and an
  inversion of envelopes below 6 Hz, then matching filters, naming each stage's misfit
  ("(below 6 Hz, envelope)", "(awi)") and reporting each iteration's; the Courant
  fraction's default in words at orders 8
  and 4, with the time step's error kept or not, its number fitting the field in DejaVu Sans
  at 320 px; the accuracy badge's words and sentence for the 2D explosion (enough), at 20 Hz
  (too coarse, with what to change) and 16 Hz (just enough, the Plan tab the same), at 4.5:1
  or more in light and dark; the 2D explosion's source made a force, a fault and a moment
  tensor and back through `#mechanism`, each value edited, the source's text checked at
  each (the size carried over, the tensor the fault's to seven figures), the units' names
  and the ⓘ's following a Gaussian, and the run set up (Apply); a source with two
  mechanisms and one with none saying so and taking the one chosen (with two, nothing
  chosen and both shown, the first taken with its own size); the 2D explosion's
  receiver line's count and end edited (its comment kept), counts 0 and 2.5 refused, a
  point added after the line and moved, a line added and the first removed with its
  comment, the count in all following, and the run set up with 72 receivers; the 2D
  explosion's snapshot's interval, field, clip, formats, plane and at edited (the comment
  above it kept), the clip emptied, the last format and an interval of 0 refused, one added
  before `[output]` and made a volume (.npy alone, no "at"), the first removed with its
  comment, and the run set up; the 2D explosion's side layers' damping, slope, interfaces
  and results' directory edited (each at the end of its table, `[model]` before the
  layers), the directory emptied for its default, the damping and slope hidden without a
  free surface, and the run set up (with three
  layers, a sphere and the 3D example's two lines and a point, every row's names); the 2D
  explosion's layer given a qs and a qp (an empty qp showing 3/4 (vp/vs)² qs, cut),
  `[attenuation]` shown and written before the model, a sphere taking the rock's quality
  factors, and the FWI tab inverting it, its quality factors held (the true model put back
  losing as the start does, Gradient, an iteration's misfit falling, Rebuilt refused in the
  memory line and at the start); the same layer losing and the FWI tab inverting for its
  quality factors (qp and qs boxes and step factors shown only where the model attenuates
  or the TOML holds them, `parameters = ["qs"]` alone written as ticked, the gradient and
  an iteration's falling misfit pictured as 1/Qs with its words and unitless ticks, its
  Download as `-qs.npy`, and with the loss emptied, qs offered until it is ticked off and
  its step factor until emptied); on a
  Pixel 7 (412 px, coarse) every target of both tabs 44 × 44 px or more, none overlapping,
  and at 320 px nothing past either tab's edge, both with each mechanism; with a mouse at
  320, 412 and 1280 px every target 24 × 24 px or a 24 px circle on it clear of the others
  (WCAG 2.5.8; the folds' summaries are 24 px for it); with WCAG 1.4.12's text spacing
  every option of either tab's selects, two stages' cards among them, within what the
  closed select shows (a `.line`'s
  select column grows to its widest option, `minmax(110px, max-content)`); an edit refused
  (2.5 iterations, -1 steps remembered, 1.5 runs from the receivers, a stage's 1.5) said on
  the FWI tab's own line and the field and the TOML as they were, as `pml_width` 2.5 and 7.5
  nodes are on the Settings tab's; a point, line, layer, sphere, snapshot and stage removed
  from the keyboard, the focus on the remove button now in its place, else the one before,
  else Add; each added from the keyboard with its Add at the window's foot at 1280 × 900,
  the Add, still focused, in view and on top; a source's x and a line's end edited within 300 ms of typing a coordinate
  beside it in the editor, the typed one kept; every placeholder shown on both tabs (a stage's "as recorded", qs's "∞") at
  4.5:1 or more in light and dark (style.css's `::placeholder`, --muted: 5.9 and 6.5).
  `web/test/accuracy.test.mjs` pins the rule's levels at their edges, its words and its
  sentences.
- `web/e2e/robust.test.mjs` checks the page under what has gone wrong before: six quick
  presses of Space, configurations applied during a live run, a load dropping an inversion,
  the page's or the solver's WebAssembly not arriving (`route.abort`: "Could not start",
  with nothing left that would ask for a set-up), no list of examples (the form waits for a
  configuration, and there is no Revert to empty it), a worker that dies (an uncaught
  exception, or a `fatal` error) being started again with the configuration it had, Run
  again after Done, a bad Apply then Revert (after a finished run, and during a live one), an
  example that arrives after a later one was chosen, one whose model files don't arrive
  (Revert brings back the example that worked), an `[inversion]` edit that leaves nothing to
  apply and that Revert keeps, a 2D grid (`fixtures/explosion-2d.toml`: its x–z plane
  alone, vy marked SH, "2D plane strain" and the kernels in the info panel, a sphere added),
  the Settings tab's 2D switch there and back (`to2d`, `to3d`; the time-dispersion
  transform off in 2D, on again in 3D) and the FWI tab's true model going with it
  (`truthAcross`; a 2D gradient that isn't blank), an example starting where
  its first snapshot looks (`readSettings(text).snapshots`; the xz plane through the source
  without one, the plane chosen kept on Apply), a table edit keeping the focus, Settings fields focused under the block
  kept in view, a parse error on a phone (a few lines, no wider than the window), the
  misfit chart after the window narrows (an inversion of `tiny.toml`; it moves from beside
  the picture to under it, wider), and no pictures
  while the page is hidden or for a gather without its panel, and the status lines' roles,
  each status written once, and a still pulse with reduced motion, and the tabs taking the
  arrow keys, Home and End (round from either end; Tab stops at the one shown).
- `web/e2e/server.test.mjs` serves the page with `target/release/vibe-rations serve`
  (`VIBE_RATIONS_BIN` for another; its tests skip, saying so, when it isn't built: `cargo
  build --release`, which CI's web job does) on a temporary data directory: the page runs on
  the server, a configuration applied leaving nothing there until Run makes its run,
  "Setting up" then "Running", named after the Plan tab's file (planned for
  that server by default); Run takes the server's step total where spheres hide a layer the
  plan counts (planned.rs's case b, 65 steps planned and 34 run: the step counter, the info
  list's Steps, "Run again");
  Marmousi2 2D (model files) gets
  its memory line, planned on the page, against the server's; Run on a run another client already
  set running (the server answers its status, or a 409 once it is done) follows it instead of
  reporting an error (the page's run made by Run and paused first); a run whose
  requests fail for a while (`page.route` aborts them) shows "Reconnecting…" and still ends
  Done; a Pause pressed meanwhile pauses it once the server answers; and a configuration
  applied while a status of the run before is on its way (`page.route` delays it) is shown
  ready to run, its progress its own; a dark page asks for values (`format=f32`, no `map`),
  the model under the section once, the traces after the first time only from where they
  were, and draws them dark; with `/api/info` answered with a machine, GPUs and speeds it
  hasn't got (`infoWith`), the Plan tab times the server's CPU by its runs at the newest's
  order and its cards as the consumer GPU, "not timed", a long CPU's name cut to the
  1000 px window's 288 px select, each driver's choice picking its card and the GPU bar
  that card's memory, and a gradient by forward runs until one has finished; a server with
  no GPU disables the three GPU choices, saying why, and has no GPU bar. These
  open the 3D explosion (`?example=explosion`): the 2D one is over at once on a server, which
  keeps no pace.
- `web/e2e/runs.test.mjs` (`target/release/vibe-rations` or `VIBE_RATIONS_BIN`; skipped,
  saying so, without it) follows the page's runs on a `vibe-rations serve` of its own over
  their lives (decision D7): a page closed (`page.close()`, which fires `pagehide`;
  `context.close()` doesn't) before Run asks the server nothing and leaves nothing; told it
  was hidden and brought back (`PageTransitionEvent`s with `persisted`: Playwright's
  headless Chromium keeps no page in its back-forward cache, going back loads it afresh) it
  asks nothing either, and Run then makes one run, its start not paused. The run set up to
  show a configuration the page can't plan (its `hidden`: a layer no rock could be, which a
  sphere covers whole; the info list's Note says why, until Run runs it, Running and Done
  without it), never started, goes with a page closed, and one closed with its run started, running or paused, leaves it
  as it was; one told it was hidden and brought back sets that run up again, which goes as
  the page does; and Run, on a server that forgets a run
  never started after a second (`--forget-unstarted 1`), sets it up again and runs it, as it
  does once a restart of the server (stopped and started again on the same port, once the
  page's requests are in) has interrupted the run before it started, which reads "not
  started" with nothing under the list, and is forgotten; Run then Pause, pressed before
  Run's answer (its 409 held on its way), set it up again, ready to run; and a second page
  attaches it ready to run, with no error, and Run there sets it up again and runs it,
  leaving the first page's run on the server. Its
  Runs list on a phone (360 px) labels every run within what the closed select shows of
  its text (its width less 36 px, measured in the page; again at 1280 px after a resize,
  where `runLabel` also fits every kind, phase and hold of a run with a long name, in the
  page's font and DejaVu Sans), shows none before Run (the configuration shown isn't a run
  yet) and then one it attaches to, which lists its outputs; a run finished before a
  restart (results only, a second server) attaches with its step count and no pictures
  asked for, downloads its traces and files as the server has them (the same bytes), and is
  deleted only once the dialog is accepted (dismissed, it stays; accepted from the keyboard,
  the focus goes to the list), after which the page shows its configuration again, planned,
  with nothing on the server.
  `remote.test.mjs` checks what is retried, the backoff and,
  against a fake server behind `fetch` (which takes a resume or pause twice, as the server
  does), statuses that arrive out of date, Run and Pause asked twice, Run on a run that has
  ended, and a status saying anyone started the run the page set up; and against one that
  keeps runs as the server does (`runsServer`, with a stub `planner` for config.js's
  `planned`, and holds on a run's making, a file's upload and a start): before Run, the
  planned run shown asking the server nothing (the info with the server's kernels, a frame
  of zero sections, planned models, an empty gather; a 3D view's slices and a volume holding
  nothing; no model over 4096 × 4096 nodes, a note saying so; Traces from the plan; its
  plan given up once another configuration is shown); Run
  making the run (named, its files sent, said one by one once they take a second, started
  not paused, `started` with the server's info and step total, the plan freed), through a
  lost connection, a start's answer lost and a start nobody answers (sent again after its
  patience); refusals at start (507, 400, 409, a file
  missing) forgotten and said; Pause before the start is sent calling Run off (what it made
  forgotten at once, the rest unsent, the plan kept), and after, pausing once started; Pause,
  a configuration shown or the page going while Run's request to make its run or a model
  file goes unanswered, answered at once (the file's request given up, the run made once
  its request is answered forgotten), and the next Run made; Run's request to make its run
  whose answer is lost, sent again with the same key (`runKey`) and answered the run it
  made, one run started and followed, the next configuration's Run another key; a
  configuration shown, or a run attached, while Run makes its run (start sent or not:
  forgotten, or left running, nothing more said of it: the race harness's A), and so Run's
  run deleted while a file is on its way (Run called off: it renews the generation); an
  inversion started or attached while Run's file or start is on its way, or while a
  configuration is planned or set up to show it, leaving Run and the configuration be (an
  inversion runs beside the run); the page going while a file is on its way (B)
  and a view changed then (C, planned, nothing asked);
  Run and Pause pressed for the configuration shown doing nothing to a run attached since;
  the plan freed once whatever replaces it; and, for a configuration the page can't plan
  (`fallback`), the run set up to show it, with the note, and what is forgotten of it: when
  the page goes (`leave`, with keepalive) or sets another up (once the pictures of it on
  their way are in), and not a run started, by the page or by anyone else, nor one whose Run
  is on its way (the server may take it first);
  a run let go as the page went not asked about again, nor pictured from a status of it on
  its way then; Run on its run once the server has
  forgotten it answered `forgotten`, and so once a restart interrupted it before it started,
  the server asked to forget it, a Pause queued behind that Run answered as on no run, and
  another page's so interrupted attached with no error and set up again on Run, unasked to
  be forgotten, but not on Pause (its state, the run kept), nor from a status on its way as
  the page set another up (the new run kept); on a started run gone, or interrupted, an
  error, the page's own too when another client started it unseen (kept, not forgotten);
  the list's labels (`runLabel`, cut to a width) and a file on its way (`sendingWords`);
  a run attached results only (progress-only frames, traces from its outputs, no pictures
  asked for), and an inversion so (a note, no `model` asked for, nor when its view changes);
  and `delete` letting the page's run go before it is deleted.
- `web/e2e/before-run.test.mjs` (the binary as above; a `vibe-rations serve` of its own)
  pins B3's promises, strictly. Nothing on the server before Run: through every example,
  an Apply, a `.toml` opened with model files of its own (made in the test), the 3D box with
  |v|, the Plan and FWI tabs and a `pagehide`/`pageshow`, the page asks only `GET
  /api/info`, `GET /api/runs` and `POST /api/estimate` (no URL names a run), the list of
  runs stays empty and the server's resident memory (`/proc`, where there is one) stays
  under 32 MiB (7 MiB measured); Run then sends exactly `POST /api/runs` (with its key), a
  `PUT` per model file and a start not paused, to Done. Run whose `POST /api/runs` reached
  the server and lost its answer (a route fetches it, then resets the connection) says
  "Reconnecting…", sends it again with its key, and runs one run to Done. While Run makes its run the button reads "Pause"
  (and the run bar's says so); Pause while a model file goes unanswered (a route
  holds it) reads "Ready to run" within 5 s with Run enabled, the file's PUT given up (the
  one failed request allowed, `net::ERR_ABORTED`, and nothing in the console), nothing left
  on the server, and the next example's Run makes its run. With the same file held, in
  DejaVu Sans at 320, 360, 412 and 1280 px, the status's words while Run makes its run keep
  off the page's name where they can (412 px and up; at 320 and 360 no status fits beside
  it, and the page says "Setting up" alone). The picture before Run is a
  paused run's first:
  explosion-2d's Model and Both and the explosion's 3D box, at 1280 px and on a phone
  (412 × 915 at a pixel ratio of 2.625, explosion-2d and loh1), equal pixel for pixel to a
  run of the same text set up paused through the API and attached in a second page (which
  opens another example first, and must ask the server for the model under the plane),
  with the same info list, title, key and steps, and Traces (.npy) the same bytes. And the
  refusals: a layer no rock could be refused at load in the set-up's own words (`vibe-rations
  check`'s), Run disabled, nothing asked of the server; the 1201 × 1201 × 801 grid's
  memory line over the server's (waited for itself, not the status), then Run saying "The
  run didn't start: the server hasn't the memory for it now …", "Not started", Run
  enabled, no run left (on a server with over 64 GiB available the test returns early,
  passing, with a diagnostic that says so: there is no 507 to see).
- `lib.mjs` has the helpers: `openPage`, `pageErrors`, `statusMark`, `waitStatus` (every
  status the page shows is logged, so wait for one that follows an action with
  `since: await statusMark(page)`; the page writes a status only when it changes, so wait for
  one the action leads to, not the one already showing), `waitReady` (the first "Ready to run", within 20 s),
  `waitStep`, `waitUntil` (any condition in the page, giving up on its errors), `steps`,
  `shownErrors` (every message `#error` has shown), `meanLuminance` (a canvas's middle
  half, WCAG's relative luminance), `lightestLuminance` (that half's lightest hundredth,
  which tells a light map from a dark one at any step of a run), `canvasHash` (every pixel),
  `canvasColours`
  (distinct colours in a canvas's middle half, away from its antialiased labels: dozens
  for a blank section, about 55, hundreds for a wavefield), `applyConfig`, `screenshot`.
  Every wait gives up at once when the page runs into an error or `#error` shows (unless
  told one is expected), and says the statuses and step it reached; `withPage` fails a
  test that leaves a message in `#error` (unless `expectError`) and adds what the page ran
  into to any failure. Wait through these helpers, not a bare `page.waitForFunction`,
  which only times out, without the cause.
- Screenshots of each state land in `web/e2e/out/` (git-ignored; `just web-e2e` empties it
  first, a test file run alone adds to it): look at them.
  `WEB_DIST=<dir>` tests another build, e.g. a copy with a deliberately broken worker.js,
  to see a new check fail.
- Playwright comes from a global install, found through NODE_PATH or `npm root -g`; there
  is no package.json. Install it with `npm install --global playwright@1.63.0 &&
  playwright install chromium` (`just lint` checks the copies of that version agree).
- The recipes `exec` node with `--test-force-exit`: a signal to `just` stops the tests and
  Chromium, and nothing left open keeps a finished run going.
- Tests live outside `web/www`, so `build.sh` doesn't ship them. Never assert speeds or
  thread scaling: CI and cloud machines share their cores.
- The `web` job in `.github/workflows/ci.yaml` builds the page (with binaryen 132's
  wasm-opt from npm; the images use Debian's 120, which passes too) and runs `just web-e2e`
  when `web/`, `src/`, `examples/`, Cargo or the toolchain changed, and keeps `web/dist`
  and the screenshots as an artifact. It builds the threads target outside `target/`
  (`WASM_THREADS_TARGET_DIR`): that build recompiles std every run, so caching it is waste.

**Speed numbers only mean something with the browser pane visible.** Hidden, it runs as a
background page and is throttled tenfold or more. Expect ~51 Mcell/s on one thread and
~230 on ten (Apple Silicon). Native timings of `View` methods are a reliable alternative:
drawing a section costs ~2 ms.

Driving it from scripts: `#run` toggles run and pause (and, once the run is done, reads "Run
again": it sets the configuration up afresh and runs it), `#reset` reloads the configuration,
`#editor` and `#apply` hold and apply the TOML (dispatch an `input` event on `#editor` after
setting it, so the form and memory follow), the tabs are `#tab-run`, `#tab-settings`,
`#tab-fwi` and `#tab-plan`, `#fwi-gradient`, `#fwi-run` and `#fwi-stop` drive the
inversion, and `#stat-step`, `#stat-speed`, `#stat-threads`, `#status` and `#fwi-stage` show
progress (the last two are `role="status"` live regions, for screen readers, written through
util.js's `writeText` only when their text changes; the status dot's pulse stops under
`prefers-reduced-motion`).

## Changing it

- New solver features show up in the web app through `vibe-rations` itself. Expose
  anything new the page needs on `View` first, with a native test in `web/src/lib.rs`, then
  wrap it on `Simulator`.
- Keep the worker protocol small: messages `open` (the visitor's model files, `[name,
  bytes]` pairs, kept in worker.js's `files.js` before the solver is ready; sent again to a
  worker started again; remote.js takes none, it puts the page's on the server), `load`, `run`, `pause`, `view`, `live`, `npy`,
  `estimate` (the page sends it with `kind: "inversion"`, for an inversion's; a run's memory
  comes from its plan), `invert`, `stopInversion`,
  `resumeInversion`, `inversionView`, `modelNpy` in (`attach` and `delete` for the
  server); `ready`, `loaded`, `state`, `frame`, `estimate`, `npy`, `inversion`,
  `inversionFrame`, `modelNpy`, `error` out (`inversionAttached`, `deleted`,
  `reconnecting`, `started` and `sending` from the server). worker.js and remote.js answer
  the same. **On a run server's page nothing is set up before Run** (B3; `docs/notes/server.md`,
  "The page's runs on the server"): remote.js is made with config.js's `planned` (app.js hands
  it the model files), and `load` plans the configuration, answering `loaded` with `id`
  null and the planned info (the server's kernels added; `note` when a plane is too large
  to plan the model under), and the view it is then asked for with a planned frame;
  Traces (.npy) gives the planned zeros. The first `run` makes the run (`create`: POST, a
  PUT per model file, the start not paused), answered by `started` {id, info} with the
  server's info, which app.js shows and takes its step total from, then the `state`;
  `sending` {file, index, count} names the file on its way once they have taken a second
  (app.js: "Sending vp.npy, 2 of 3", the name cut by `sendingWords`, or counted, in the
  status line's room beside the page's name, `statusRoom`; "Setting up" from the press to
  the start's answer, and where not even the count fits). A refusal then is `error` with `during:
  "start"` ("The run didn't start: …", status "Not started"), the run made forgotten. One
  `making` record and a generation that every load, attach, delete of the run shown or
  being made and the solver's end renew (`renew`; not an inversion, which runs beside the
  run) decide whether Run may go on:
  before its start is sent, a Run replaced or called off (Pause, `leave`) has what it made
  forgotten, after, it is the visitor's started run. Replaced or called off, Run stops
  waiting at once (`making.stop`, which aborts a model file's PUT; the POST that makes the
  run is left to answer, and its run forgotten then), since Pause and the next Run wait
  their turn behind it in `controls`; `run` and `pause` are stamped
  with the generation (`load`), so a press for the configuration shown does nothing to a
  run attached since. A configuration the page can't plan though it may run (`fallback`
  "large" or "spheres") is set up on the server, paused, to show it (`setUpToShow`, `loaded`
  with its `id` and a `note` saying why): the one exception, and the only run the page ever
  sets up and leaves unstarted. A run attached
  on the server comes `loaded` with `live`: false when the server no longer holds its
  wavefield, and then its frames are progress only and `npy` reads its written outputs
  (`vx.npy`) rather than the traces, which the server would refuse (409). `delete` lets the
  run go first if the page is on it (no status of it may land after), then deletes it; the
  page sets its configuration up afresh when it was the page's run. remote.js has `leave()` besides, which app.js calls on
  `pagehide`: it calls off a Run whose start isn't sent yet and has the server forget what
  the page made and never started, a run Run made or one set up to show (`POST …/forget`,
  with fetch's `keepalive`, so it goes as the page does), and nothing else, so a started
  run, running or paused, outlives the tab (decision D7). Nor a run whose start, or Run, is
  on its way (`startSent`, `starting`, from the press to the answer): the forget, on another
  connection, can reach the server first and delete the run the visitor started. It must
  send at once, inside the event, hence a method and not a message; it lets the run go (and
  the planned configuration with a Run it called off), and says whether it did, so that a
  page brought back from the back-forward cache (`pageshow`, `persisted`) sets its
  configuration up again; with nothing made it says no, and the page is as it was. Replacing
  a run set up to show (a load) sends the same request, once
  the pictures of it on their way are in, and the server keeps a run anyone has started since
  (409). A view whose status was on its way as the run was let go draws nothing of it
  (`redraw` frames the run it asked about, if it is still the page's): framed as `this.id`
  read then, it asked for `/api/runs/null/…`, a 404 that failed `runs.test.mjs` once in the
  whole suite. Run on that run once the server has forgotten it (a 404: an hour without a word
  about it) is answered by a `state` with `forgotten`, and the page sets the configuration
  up again and runs it, as Run again does; a picture asked of it meanwhile is no error. So
  is Run on it once a restart of the server has interrupted it (a 409, and a status with
  `started` false: `answer`, `remake`), which the server is then asked to forget, as it has
  nothing to keep; a run started and then interrupted still answers with its error. Another
  page's, attached from the list, attaches with no error (`report`) and is set up again alike,
  but not forgotten: it is that page's to forget, or the server's in its time. The page
  takes `forgotten` whatever request came after it, and runs the run set up again only if
  Run is still the latest (`ask` sets `state.running` so): dropped as out of date behind a
  Pause pressed before Run's answer, it left Run doing nothing until a reload, as the solver
  had no run left (`run: null` on every request after).
  `web/www/protocol.js` types them all (JSDoc, decision D10: no TypeScript compiler in the
  build or `just lint`), each message its own typedef, `FromSolver` their union. `just
  web-check` (CI's web job, before the build) runs tsc over the files marked `// @ts-check`
  (`web/jsconfig.json`: protocol.js, remote.js, worker.js and scheduler.js so far), so a
  message sent with a field its type lacks, or a field renamed on one side, fails there.
  Install it as Playwright is: `npm install --global typescript@6.0.3`. A new message goes
  in protocol.js, here and in the README in the same change; a file newly marked must pass
  `just web-check` first.
  A `frame` has `step`, `totalSteps`, `time`, `speed`, `paced`, `peak` (the largest velocity
  anywhere; a server's comes with its pictures, `X-Peak`, so none with live pictures off), `clip`, and, with live pictures, the `section`'s values
  `{width, height, clip, values}` (a plane's) or the `slices` `{yz, xz, xy, clip}` (a 3D
  view's, three such sections and the largest of their clips, which they share) and, when the
  view shows it, the `volume` of |v| `{width, height, depth, stride, max, clip, values}`
  (bytes, `View::volume`; with `show` "volume" no slices, and the frame's `clip` is the
  volume's), the models
  under them that the frame before didn't show, `underlays: [{key, width, height, shade,
  vp, vs, rho}]` (vs and rho null from a server older than the model view; the page keeps the last few by `key`, "xz 3", and touches those shown each frame) and
  the `gather`'s traces `{component, receivers, samples, recorded, values}`, its arrays
  transferred, with the `view` they are of (the page's replay keeps one view's sections, and
  values of the old view still on their way after a change mustn't open the new one's).
  `view` carries `{field, plane, index, at, show, gather}` only (the picture, Wavefield,
  Model or Both, and the model's parameter are the page's; `show` is "slices" while a 3D
  view shows the model, app.js's `boxShows`; `plane` "3d" with `at`, the
  node (i, j, k) the slices go through: yz at x node i, xz at y node j, xy at z node k, and
  `show`, "slices", "both" or "volume"; scheduler.js's `cuts`, `showsVolume` and `gathered`,
  which remote.js shares): **the gain, the colour map and the box's
  camera are the page's**, so changing them posts nothing to the solver
  (`?debug` counts what is posted, `window.__vr.posted`, and says what colours sections,
  `window.__vr.renderer()`). `inversionView` carries `{parameter, show, plane, index, gain,
  map}`: an inversion's pictures are still the solver's, in `map` (`classic` or `dark`,
  below), which remote.js passes to the server as `?map=`; the page sends it on a change of
  gain or scheme only while an inversion is shown (`fwi.lookChanged`).
  `run` and `pause` carry an `id`, which the `state` answering them carries back: the page
  toggles on its own requests and ignores states sent before its latest was handled. `run`
  may carry `until`, a step at which the worker's scheduler pauses the run, sending a `state`
  without `done` (`?debug`'s `window.__vr.pauseAt(n)` makes the next Run carry it, once; the
  tests' `lib.runTo`); remote.js ignores it, so a test on a run server pauses a run long
  enough to be paused by hand (`long`). `error`
  has `fatal: true` when WebAssembly broke (a `WebAssembly.RuntimeError`), and `inversion`
  `cleared: true` when a load dropped the inversion. On a fatal error, or an exception the
  worker didn't catch (`onerror`), the page terminates the worker, starts another and sets up
  the configuration the dead one had, saying so until the run goes on; `error` with
  `during: "init"` (or a worker that dies before `ready`, or the page's own WebAssembly not
  loading) shows "Could not start" instead, and disables what would ask for a set-up.
- **remote.js doesn't cry wolf:** it sends run and pause to the server one after the other,
  in the page's order; the server takes a resume of a running run, or a pause of a paused
  one, as done (200, its status: another client's, or ours sent again through a dropped
  connection), and a 409 (the run has ended: done, failed or interrupted) is answered with
  the run's state on the server, not an error of its own (a run that failed, or was
  interrupted after it started, says so); Run's 409 on a run a restart interrupted before
  anyone started it, the page's own or another page's attached, sets it up again and runs it
  instead (`remake`); and following
  a run or an inversion goes on through a lost connection (fetch's `TypeError`, or 502–504
  from a gateway): it sends `reconnecting` (the page shows "Reconnecting…") and tries again
  after 0.5 s, doubling to every 10 s, until the server answers; any answer of the server's
  own ends it as before. A request that follows a run (a status, a picture, the gather, Run
  and Pause, and the start of the run Run made, with the status that answers its 409) gives
  up after `PATIENCE_MS` (20 s) without the start of an answer, and counts
  as a lost connection (`call`'s `patience`, a `TimeoutError`): frames go one after the
  other, so one request nobody answered (a tunnel that died between polls) once held the page
  at "Reconnecting…" for good. Only the wait for the answer's headers is bounded, so a large
  picture over a slow line still comes. A start is answered once its run is set up, so a
  longer set-up reads "Reconnecting…" until a start sent again finds the run started. The
  request that makes Run's run and those of its model files have no patience: it would count
  until their whole body is up. Run and pause requests wait through a lost connection the same way,
  so a Pause pressed then isn't lost, and a picture asked for (a view change) that the lost
  connection takes once a poll follows the run is left to the poll to draw. A status is reported only while it is the latest
  word: one asked for while a run or pause request was on its way, or answered after one
  began (`changes`, `pending`, `fresh`), or of a run a load has replaced since, sends no
  frame or state, and following goes on; every request is built from the run id it started
  with, never `this.id` later. A poll asked for while one is ending polls once more. A run
  is named after the Plan tab's file.
- **Small runs are paced** (`scheduler.js`, `PACE_MS`, `FRAME_MS`): watched (live pictures
  on), a run takes at least 8 s, a picture at least 1/60 s: each picture takes the steps that
  are the run's share of `PACE_MS` for the time the picture before took (its chunk, its
  drawing and the messages after it), so a 2D example plays over a few seconds instead of in
  four chunks, however long its pictures take; a `frame` then carries `paced: true` and the
  page shows "paced to watch" for the speed while it runs ("–" once paused or done). A frame
  says `paced` only once `PACED_RUN` pictures in a row were (and stops once as many weren't),
  so a run about as long as the pace by itself doesn't flash it for an odd quick picture. A
  run that would take longer than that by itself
  takes more steps a picture than the pace allows, and is neither slowed nor said to be; with
  live pictures off nothing is paced. The worker passes `sleep`; tests without it aren't
  paced.
- **Autoplay:** an example chosen (or loaded with the page) that is small (2D, or under
  `AUTOPLAY_CELL_STEPS` = 5·10⁸ cells × steps) runs by itself in the browser, not on the
  server, unless `prefers-reduced-motion` or `?autoplay=0`; set up while the page is hidden
  (a tab opened behind another), it waits to be seen (`state.autoplay`, `playWhenSeen` on
  `visibilitychange`), unless another set-up or a run or pause came first, since hidden it
  would run to the end without a picture. `lib.mjs`'s `openPage` adds
  `?autoplay=0` unless given `autoplay: true`, so tests start paused. `#play-overlay` (over the
  section's middle before the first step, small in its bottom-left corner, off the picture,
  once paused) and the phone's `#run-bar` (under 860 px:
  `#run-bar-play`, progress, time) follow `#run` through a MutationObserver.
- **The page colours the solver's values** (`field-view.js`, M4). `renderer()` draws a
  section `{values, width, height, shade, clip, map, scale}` at the plot's size in device
  pixels: on the GPU (`GlRenderer`: one WebGL2 context on a canvas off the page; the values
  and shade as R32F textures read with `texelFetch` and interpolated bilinearly in the
  shader, since float textures needn't be filterable; the map's 256 colours as a texture;
  image.rs's `Map::over` in the shader, rounded as Rust rounds) or, without WebGL2, with
  `?gl=0`, or once a draw fails (a lost context, a section larger than `MAX_TEXTURE_SIZE`), on
  the page's thread (`CpuRenderer`, config.js's `colourSection`, which is
  `view::colour_section`: the solver's own picture, about 600 pixels across, smoothed up).
  plot.js copies either onto `#section` under its axes, so `#section` stays one 2D canvas
  (sized at the device pixel ratio) whose pixels and drawn text the tests read; this, not the
  roadmap's `<vr-field-view>` custom element. The clip is the solver's over the page's gain.
  The model under a plane comes once per plane and position (`state.underlays`, the last
  `UNDERLAYS` = 8, those shown always among them, cleared with the run); without it the
  shade is 1 (nothing lifted). The pointer over the section shows
  `#readout`: where (`formatLength`), the value read between the nodes as drawn
  (`util.js`'s `bilinearAt`), with `withPrefix`'s SI prefix (Rust's `image::engineering`),
  and vp at the nearest node.
- **The 3D view** (plane "3D", a 3D run's where WebGL2 is: `#plane-3d`, `renderer().boxes`).
  The three slices through one node in a box (`drawBoxView` in app.js, `GlBox` in
  field-view.js, the geometry in `box.js`), coloured by the section's fragment shader under
  another vertex shader, with a depth buffer, each slice's outline and the box's edges as GL
  lines over them; on its own WebGL2 context and canvas (alpha, depth), copied onto `#section`
  as a section's picture is, so the tests read its pixels and drawn text the same way.
  Parallel projection (lengths read the same along an axis anywhere on the box), world X =
  x, Y = −z, Z = −y; `CAMERA` (azimuth −35°, elevation 25°) looks from in front, left and
  above. The scale fits the box at the camera's elevation whatever its azimuth, so turning
  round never zooms (tilting does, a little); a slice's values go to the GPU only when they
  change, so turning sends nothing. A drag turns the box (`TURN_PER_PIXEL`; within 4 px it is
  a click), the arrow keys too when `#section` has focus (it is focusable only in 3D),
  Home or a double-click sets `CAMERA` back. A click picks the nearest slice under the
  pointer (`pick`: the ray of the parallel projection against each slice's plane) and moves
  the other two through the point, to the nearest nodes; the readout says x, y and depth
  there. The axes (`axisEdges`): for each, the edge of the box's outline (one face beside
  it towards the viewer, the other away) lowest on the screen for x and y and leftmost for z,
  ticks pointing away from the box, the name along the edge; a label that would touch one
  drawn already is left out (`look.test.mjs` turns the box round and checks none touches or
  leaves the canvas, on a laptop and a phone). Sources and receivers are drawn over the
  picture, faint where a slice is in front of them. No CPU fallback: without WebGL2 the
  option is hidden, and a draw that fails goes back to the x–z plane and says why.
- **The picture as files** (`export.js`; `#download-section` "Picture (PNG)",
  `#download-replay` "Replay (WebM)"). `render(parts)` draws the section's canvas with what
  the page says of it in HTML around it, laid out as style.css lays it out: the title and
  time, each colour scale shown (`#section-legend`, `#volume-legend`: the bar canvas
  stretched, the tick spans' text at their `left`, a label a narrow screen hides left out,
  the caption wrapped) and the key (`state.key`, the items drawKey made, marks from plot.js's
  `MARKER`). For the PNG the section is drawn again at `max(2, devicePixelRatio)` (at most
  4096 px across) through plot.js's `atRatio`, which `prepare`, `plot` and the 3D box take
  their pixel ratio from (`pixelRatio()`: never read `window.devicePixelRatio` for a
  section's canvas), then drawn again at the screen's. The WebM records a canvas off the page
  (`captureStream(0)`, a `requestFrame()` per picture) at 30 frames a second through the
  replay's time as Loop plays it (3 to 8 s and the last held 0.6 s), each frame `render`ed at
  the screen's pixels and the size of the first's or the last's, whichever is larger; then
  the scrubber goes back where it was. VP9 where `MediaRecorder` has it (headless Chromium
  does), else VP8; the button is hidden without `MediaRecorder` or `captureStream`. A change
  of view or a run resumed while it records stops it and says so. `e2e/export.test.mjs`
  checks the files' sizes, the texts drawn into them, the scale's colours under the picture
  and the WebM's header, and keeps them in `e2e/out/`.
- **What a screen reader is told** (M7; `e2e/a11y.test.mjs`). Every control and picture
  has a name in Playwright's accessibility snapshot (`locator.ariaSnapshot()`, on every tab,
  in 3D, with an inversion and a trace shown): give a new one a `<label>`, an `aria-label`
  or `aria-labelledby`. The pictures are `role="img"` named by their visible titles
  (`aria-labelledby="section-title section-time"`, `gather-title`, `trace-title`,
  `inversion-title`), so a title written keeps the name current with no code; the misfit
  chart says the table lists it. A slider inside a `<label>` with an `<output>` gets no name
  in Chromium, so each is `aria-labelledby` its name's span and `sliderSays` writes its
  output and its `aria-valuetext` ("y = 160 m", "×2") together. Tabs are the ARIA pattern
  (arrows, Home, End; `aria-controls` their `panel-*`), as the WAI-ARIA Authoring
  Practices' tabs pattern has them. The Settings tab's table rows are named by form.js
  (`fillRows`, below), and the test checks them with the rest.
- **A field's help** (M7; `web/www/help.js`, `docs/notes/page-forms.md`, "The Settings form speaks
  plainly"; `e2e/form.test.mjs`). To give any field its ⓘ, write it in the HTML with
  `data-help` on the element that holds it (one sentence: what it does, its default, when to
  change it, from config.rs's doc comments or the README, never guessed) and, inside, an
  element of class `name`, the field's name in words (a `<label>`, a `<span>` that names a
  group through `aria-labelledby`, or a check box's label), then call `addHelp(root)` from
  help.js once it is in the page: form.js's `initForm` calls `addHelp()` for the whole
  document, so a field in index.html needs nothing more; one written later needs a call with
  its container (a field already helped is skipped). It puts a
  `<button class="help-button">` named "About <name>" after the name (the two in a
  `.name-line`), a hidden `<p class="help">` last in the field (`data-help-id` fixes its id,
  else `help-N`), and describes each input, select and textarea in the field by it, after
  whatever already describes them (a table as a whole, not its cells). Keep the field's own
  `aria-describedby` in the HTML, not set later, or it replaces the help's id. The line is
  closed at first and not remembered. In form.js the help buttons stay enabled when the form
  is disabled. The FWI tab's fields are in `#fwi-fields`, which the form disables with its
  own; those folded in `<details>` are described by their help all the same, and a test
  that measures or names them opens them first (form.test.mjs's `openFolded`). Under a finger the button is 44 px (style.css's coarse block for the Settings
  and FWI tabs). A sentence that shows the ⓘ (`.help-mark`, hidden from screen readers)
  says "About" beside it in a `.unseen` span, as the buttons are named, so it reads "Each
  About button says …" rather than "Each button", which is untrue of Add or Remove. A
  command-line flag in a help ("--remote") is kept whole on its line (help.js's
  `flagsWhole`, a `.nowrap` span; a hint written in index.html wraps its own): a browser
  breaks after a hyphen, and at 320 px "--gpu" and "--reconstruct" broke there, "-" over
  "-cpu" at 412 (form.test.mjs's flags test, at 320, 360, 412 and 1280 px).
- **The tables' rows are named** (form.js's `fillRows`, its `{what, columns}`): each input
  "<what> <row>, <column>" and its remove button "Remove <what> <row>", set at every fill. A
  new column needs its name in `LAYER_COLUMNS`, `SPHERE_COLUMNS`, `LINE_COLUMNS` or
  `POINT_COLUMNS`, and a card's `::before` name in style.css and a header in index.html
  whose words are in it (WCAG 2.5.3: the tables are rows from about 560 to 860 px, cards
  elsewhere; form.test.mjs checks all three). A cell `[path, value, index]` with an index edits that element
  of the array at `path` (a centre, a line's end, a point), and a fourth element `"count"`
  takes whole numbers from 1 alone, `"q"` (a quality factor) may be emptied, which removes
  its key; a fifth is the input's placeholder; a value refused shows the written one
  again.
- **The form catches up before an edit** (form.js's `catchUp`, a capture listener for
  `change` and `click` on `#settings` and `#fwi-fields`): the form follows the editor 300 ms
  after typing rests, and an edit builds on what it read last (an array's other elements, a
  row's `tr.row`), so with the text changed since, it is read again first, the control acted
  on keeping its value (`change` fires once the focus has left, so `fill` wouldn't spare
  it). A new handler under those roots needs nothing more.
- **The focus after a removal** (form.js's `focusIn` and `keepFocus`, called by
  `fillRows`, `fillSnapshots` and `fillStages`): a remove button pressed from the keyboard
  takes its entry away and the focus with it to the page's body (WCAG 2.4.3), so a list
  rebuilt with the focus in it gives it to the remove button now in that place, else the
  one before, else the list's Add (`fillRows`' `add`). And an Add pressed keeps the focus
  while its entry goes in above it, so a card a few lines tall pushed it, and its ring,
  below the window's foot: `keepAddInView` (from `showAccuracy`, last after a fill and
  after a plan, whose badge moves what is under it) scrolls a focused one in `ADDS` back
  with `block: "nearest"`, the page's scroll-padding keeping it clear of the sticky bars. A
  new list of entries needs all three.
- **An edit refused** (form.js's `refuse`): what `settings::edit` refuses (2.5 iterations,
  a negative count) is said on both tabs' lines, `#settings-error` and `#fwi-error`, so the
  one in view says it, until the next edit is written; and every field shows what the
  configuration holds again (`restore`, which writes the focused field too), so no field
  keeps a value the TOML hasn't. A field that can't be empty, emptied, is restored so too.
- **Settings sections** (M7; `docs/notes/page-forms.md`, "The Settings form reaches what the
  configuration holds"). A field that edits a part of the configuration the form didn't
  have needs: the value in `settings::settings`'s JSON (defaults filled in, as `Config`
  reads them); an edit `settings::edit` takes, with native tests that run it over every
  example it applies to (read back it gives what was set, every comment survives, `Config`
  parses the result: `values` and `comments` in the tests); a new whole-number key in
  `INTEGER_KEYS`, a new key of a table the form writes in `KEY_ORDER`, and a new section in
  `SECTION_ORDER` (where a first one goes: `section_position`); and the field in index.html
  with its `data-help` and name. **A source's mechanism**: `#mechanism` posts
  `{path: "source.N", mechanism}`, which writes that one alone in place of the source's
  (`set_mechanism`, `mechanism_as`); the fields of each are `data-mechanism` blocks that
  `showMechanism` shows one of; a source with none or several shows those it gives with
  nothing chosen in the picker, as a choice of the option already shown fires no `change`
  (so the first given, shown chosen, could never be taken alone with its own size). A size's name is written from `SIZES` by its `data-size`
  ("moment", "force", "tensor"; `data-prefix` before it) and its inputs' names from
  `data-label`, both with the unit the wavelet gives and "per m" in 2D; `renameHelp`
  (help.js) names the ⓘ again when its field's name changes. Inputs with `data-big` show
  numbers outside $10^{-4}$ to $10^{6}$ in exponent form, as `settings/form.rs` writes them,
  and so do the tables' cells (`tableRow` marks them; a qp alone may be 1e9), which are
  cut without "…", as their values overflow by a pixel at most.
  **Snapshots**: a card per `[[snapshot]]` cloned from `#snapshot-card` (index.html's
  template; `fillSnapshots` names each control "Snapshot N, <its label>" at every fill),
  edited through one `change` listener on `#snapshots` (`editSnapshot`, by each control's
  `data-key`); a new field goes in the template with a `data-key` and a `<span>` label
  before it. **An inversion's stages** are cards the same way (`#fwi-stage-card`,
  `fillStages`, `editStage` by `data-stage`), put in first with `settings::edit`'s
  `{path: "inversion.stage.N", insert: {...}}`, which puts a table before entry N of any
  array of tables. A plain field needs only its `data-path` (`editPath`): a check box writes
  true or false, a select its value, a number field its number (emptied, the written one
  comes back), a text field its text, and an empty text field removes the key, so the
  configuration's default holds (`output.dir`'s "out", which `settings` then fills in).
  A number field with `data-optional` is removed when emptied too (the attenuation's
  reference frequency). Fields that mean something only with another (`#sponge-field`,
  `#slope-field` with the free surface; `#interfaces-field` without model files;
  `#attenuation-fields` where the model attenuates, `settings`'s `model.attenuates`) are
  hidden in `fill`. **Quality factors** are the layers' and spheres' `qp` and `qs` columns
  (`qualities`); **`[attenuation]`** is `fillAttenuation`'s, its band's two inputs
  (`data-band`) written together by `editBand`, its defaults (`settings`'s
  `attenuation.default_band` and `default_reference`) shown as placeholders and in
  `#attenuation-default`, which the fields are described by.
- **The editor** (M7; `web/www/editor.js`, `web/www/share.js`, `docs/notes/page-forms.md`, "Copy
  link puts the configuration in the page's address"; `test/share.test.mjs`,
  `e2e/editor.test.mjs`). A link is `#config=` and the text's UTF-8 as raw DEFLATE in
  base64url without padding: `encode` and `decode` in share.js, which touch no document, so
  Node tests them with its own CompressionStream. `decode` refuses (a `Refused`, its message
  in words) what isn't base64url, doesn't decompress, unpacks past `LIMIT` (1 MiB) or isn't
  UTF-8, and feeds the decompressor `SLICE` (1 KiB) at a time, reading as it goes, so a bomb
  stops at the bound: don't hand it the whole payload as one chunk (the standard decompresses
  a chunk whole; share.test.mjs counts the writes, as Node's decompressor holds back by
  itself and what it gives can't show one). app.js reads the address once as it loads
  (`linkRead = linked()`), and the solver's first `ready` opens it (`openLink`,
  `openShared`: `openConfiguration` as `shared.toml`) in place of the example, set up at
  once in the browser and left for Apply
  on a run server's page (`setUp: false`, `state.linkWaits`: whoever sent the link chose
  its size, and the server's memory is shared; since B3 Apply plans it on the page and Run
  sets it up there, so that reason is gone and the wait stays until the owner decides);
  a refusal is `state.notice`, which `loaded` shows
  where it would clear the error box. `forgetLink` takes the hash out when another
  configuration takes its place (`loadExample`, a `.toml` opened, a run attached); a
  `hashchange` opens a link pasted over the page; one pasted while the page starts (before
  the first `ready` has taken `linkRead`) takes `linkRead`'s place, and `openLink` opens
  the latest (opened at once, it was set up before the worker was there, then taken for an
  example and out of the address). Copy link uses `util.copy`, which says
  whether it copied. **Why the text doesn't read** (`docs/notes/page-forms.md`, "A configuration's
  error is said at its place"): config.js's `configError` (settings/form.rs's `config_error`)
  gives `{message, line, column, from, to}` (characters from 1; UTF-16 code units for the
  selection; a CRLF one unit, as the textarea's value has it) or `{message}` for an error
  with no place, or for the reading itself failing, never a throw; `placed` words it "Line L,
  column C: …", for the editor's line and the form's. editor.js's `followText` (each of
  app.js's `edited` runs) calls `checkText`, which says a new reason once typing has rested
  `REST` (1 s, from the editor's own `input` events) and clears one at once; keep it off the
  selection: only Show (`showPlace`) moves the caret, and `depthOf` scrolls the editor to the
  place, as Chromium doesn't. Tests: settings/form.rs's native ones (multi-byte text and CRLF
  before the error, every example), wasm.test.mjs (JavaScript's string indices are the
  offsets), and editor.test.mjs (typed, said after the rest, the caret kept, Show; a header
  left open).
- **The accuracy rule** (`web/www/accuracy.js`): the Plan tab's card (plan.js) and the
  Settings tab's badge (form.js's `showAccuracy`, from app.js's `state.plan` through the
  `planned` hook, called from `showPlanned` and each `refreshForm`) both call
  `accuracy(plan)`, so change the levels, words or sentence there, once.
- **Threads by the run's size** (decision D13; `threadsFor` in app.js, config.js's
  `threadsOf`, `Simulator.threads` and `threads` in `web/src/lib.rs`, `solver::tasks`). A
  run under 65,536 nodes (`ONE_THREAD_BELOW`) steps on one thread, the single-threaded
  `pkg/` and no `workerHelpers.js` workers; a larger one on as many as its step has tasks
  for (bands of 4 rows across y in 3D, 16 rows in 2D: `solver::tasks`), one per 16,384
  nodes at most (`NODES_PER_THREAD`) and one per core. `load` compares that with the
  worker's (`state.workerThreads`) and, when they differ, starts a worker on the new number
  (`useSolver("browser", threads)`) and posts the set-up to it at once: a worker keeps
  messages that come before it is ready, the visitor's model files and Live go first, the
  FWI tab's inversion is cleared (it was the old worker's) and its estimate asked again, and
  `on.ready` says nothing for a worker started so (`state.respawned`), so the status goes
  "Setting up", "Ready to run". `?threads=N` and a page that isn't isolated fix the number.
  **Threads** says "1 of 4" when the policy took fewer than the cores (its title says why);
  a speed is kept under the threads the run had (`measuredSpeed`), and the Plan tab's
  "This browser" times a configuration on the threads it would get here. The limits were
  measured in headless Chromium on 4 cores (`docs/notes/page.md`, "Threads by the run's size"): a
  band's hand-over between WebAssembly's threads costs about as much as tens of thousands
  of nodes' updates, so the 2D examples ran 3–10 times slower on 4 threads than on one.
- **Click moves the source** (`#move-source`, under Live pictures; `moveSourceTo` in
  app.js). A mode, offered once a run with sources is set up: while it is on, the section's
  cursor is a crosshair (`data-mode="source"`), `#move-hint` says what a click does (and
  stands in for `#box-hint` in 3D), and a click on a plane's picture, or on a slice of the
  box (`pick`, as moving the slices does; a drag still turns the box), puts the source
  nearest the point there. Only the coordinates the click gives change (a plane's two; a
  slice's three), each on the nearest node clear of the absorbing layers (`info.layers`;
  none above a free surface). The new position goes into the TOML through config.js's
  `editConfig` (`source.N.position`), as the form writes it, and the run is set up again as
  Apply would, so the move is undone by editing the configuration, and a set-up that fails
  says why. A click off the picture, or onto the node the source is on, does nothing.
  `e2e/move.test.mjs` clicks a plane and a slice and reads the positions from the editor.
- **The energy sparkline** (`#energy` under the Run section's numbers, `#stat-peak`,
  `#energy-flag`; `energy.js`). Each frame's `peak` goes into `state.energy` (thinned to 512
  points), drawn on a log scale against time with the sources' time shaded
  (`info.sources_until`, `Wavelet::quiet_after`: t0 + 1.5/f0, the latest of the run's
  sources) and a dot at the picture shown. `growth` flags a run whose peak, once the sources
  are quiet, passes 10 times the largest while they acted (`PAST_SOURCES`) or 30 times the
  quietest it has been since (`GROWTH`; peaks under 1e-6 of the largest don't count as the
  quietest), the verdict kept (`state.unstable`) and the line drawn in `--warn` from where it
  grew; a run error that says "blew up" flags it too. The limits were set from runs: across
  the examples and the e2e fixtures (all but Marmousi2, whose files the cloud hasn't got) the
  largest rise from the quietest was 1.76 (LOH.1; layered-2d 1.57, a wave into the soft layer); the CPML
  instability along a free surface (`e2e/fixtures/blows-up-2d.toml`) grows tenfold every 3–4
  s from 0.3 m/s and is flagged at 10.5 s of the 132 it takes to blow up. A slower growth
  (a 6 m S wavelength on a 10 m grid, about 8 times in 13 s) passes 30 only later: the line
  shows it before the flag does. The flag is a live region (`role="status"`), empty when
  there is nothing to say.
- **The model view** (`#pictures`: Wavefield, Model, Both; `state.view.picture` and
  `parameter`, the page's alone; `model-view.js`). Model draws the underlay's vp, vs or ρ
  (`#parameter-field`, in the Field's place) through the section's shader with `centre` its
  range's middle and `clip` half its width, linear, in `lut("model")`, viridis
  (`image::sequential_lut`, an inversion's model pictures' colours; on the CPU config.js's
  `colourModel`, `view::colour_model`, the same picture as `Pictures::section`'s model). The
  range is the whole model's (`info.vp_range` and the rest), so slices and planes compare.
  Model and Both outline the interfaces (`interfaces`): between two nodes whose jump, the
  largest of vp's, vs's and ρ's over their ranges, is at least `JUMP` (2%) and larger than
  the jumps beside it along the row or column (the first of two equal), drawn along the cell
  boundary halfway between them, runs of them merged: so a band-limited interface's side
  lobes, a gradient and cell-averaged nodes draw one line or none, and the lines are where
  the grid has the interfaces, steps and all. In 2D plot.js's `overlay` strokes them over the
  picture, under the marks, in `--ink` on a halo of `--panel` (`strokeSegments`), and Model
  dashes the absorbing layers' inner edges (`layerEdges`, from `info.layers`, [lo, hi] nodes a
  axis: `View::info`); in 3D they are GL lines on the slices (`onSlice`, `scene.lines`),
  drawn after the slices, which are pushed back, so slices in front hide them. A 3D view
  showing the model shows slices only (no |v|, no Show), and asks for them if it showed |v|
  alone; nothing else in the picture's choice posts anything. The readout adds vs and ρ, the
  key the lines, and Model's key drops the shade's entries. `model.test.mjs` checks the
  colours, the lines, the CPU's picture and what is posted.
- **|v| in the volume** (`#box-show`: Slices, Slices + |v|, |v|; `view.show`). The solver
  sends the particle speed over the whole grid, layers included, as a byte a block
  (`View::volume`): each block of stride³ nodes' largest |v| (a value per block would alias
  a wavefront narrower than it), round(255 √(|v| / max)), the stride the smallest that makes
  at most `VOLUME_BLOCKS` (2²¹, 128³) blocks and 256 along an axis (every WebGL2 takes a 3D
  texture that size); from a server remote.js asks for 2¹⁹ (`volume?blocks=`), half a MiB a
  frame. A node's |v| is from the three components at its own index, half a node apart: a
  picture needs no more. Its scale is a section's: the blocks' 99.5th percentile, no less
  than a fifth of the largest it has had, nor 1e-4 of the largest |v|. `GlBox.drawVolume`
  marches each pixel's ray (a rectangle over the canvas; with a parallel projection every ray
  goes along −toward) front to back through an R8 3D texture, filtered: about a block a step,
  the colour map's upper half for the colour, opacity per length ∝ (|v| / clip)² (so a
  wavefront shows and what trails it stays nearly clear; `OPAQUE_ACROSS`), stopping at the
  first slice it meets, premultiplied, blended over the slices; then the box's edges. With
  |v| alone the sliders, the slices' legend, the readout and clicks on slices go; its own
  legend (`#volume-legend`, 0 to the clip) shows instead. Making it takes 8 ms for 6 M nodes
  on 4 cores (16 on one; `slices_cheaply`), and drawing 128³ blocks about 200 ms a frame in
  headless Chromium's SwiftShader, a few ms on a GPU. Its working memory (5 bytes a block, 10
  MiB at most) is inside the browser's `MARGIN` for pictures, whatever the grid, so the plan
  doesn't count it (`a_volume_is_a_byte_a_block_and_fits_in_the_margin`).
- **The gather is the page's** (`gather.js`, display only: the download is the solver's
  traces). `layout` puts the columns by offset from the first source along the receivers'
  line (positive towards +x, or +y), when they lie evenly along one horizontal line
  (within 1% of a spacing); else the receivers' own order, numbered as before. `scale`:
  `trace` (each to its peak, floored at 1e-3 of the largest as image.rs did), `true` (one
  scale, the clip in the field's unit for the colour bar) or `agc` (each sample over
  `AGC_FULL` times the RMS within 5% of the record each side, floored at 1e-2 of the largest
  trace's RMS, so the precursors before the first arrival stay faint); the gain applies to
  all three. Drawn as colours (`colours`, a row per device pixel, each the sample it starts
  in), wiggles or variable area (`wiggles`, the least and largest of a pixel's samples past
  one a pixel). A click on a column plots that receiver's trace under the gather
  (`#trace-panel`, `traceLine`, y up through plot.js's `up`), the replay's moment dashed
  across it. At 1200 px and wider the gather sits beside the section (style.css's grid), and
  its toolbar (`#gather-scale`, `gather-mode`) is under it, so the canvas starts high.
- **Replay** (`replay.js`): the page keeps the run's sections' values, `{step, time, clip,
  view, width, height, values}`, within `BUDGET` (256 MB of values, in the page's
  JavaScript heap, apart from the solver's WebAssembly; a sixteenth of
  `navigator.deviceMemory` where that is less): when full, every other one goes and from then
  on every other new one is kept, so the sections held still run from the first step to the
  newest (always held: it is on the screen). They are coloured when shown, with the gain and
  map the page has then, so a change of either recolours the replay and leaves it where it
  is. Paused or done with two or more, `#replay` shows `#loop`
  (`aria-pressed`), `input#scrub` and `#scrub-time`; while a picture of the replay shows
  (`state.scrub`, or the loop), `#stat-time`, `#stat-step`, `#run-bar-time` and both
  progress bars are its, a
  dashed line marks its time across the gather (plot.js's `cursor`) and the play button
  steps aside, back once the replay ends (`toLive`). Each section keeps the `view` it is of
  (field, plane, position), and the title, axes and marks are drawn from it: with Live
  pictures off a change of view draws nothing new, and the sections there are still say what
  they show. `ask("run")` goes back live; `load` and attaching clear it; a frame of another
  field, plane or position (`viewKey`) restarts it. Its interface (`add`, `at`, `find`,
  `length`, `last`, `restart`, `clear`) is all the page uses.
- **The plan** (`plan(text, files)` in config.js; `plan` in `web/src/lib.rs`, over
  `memory::preview`): what `vibe-rations plan --json` prints and the server's `POST
  /api/plan` answers, for any configuration, however large (counted in 64 bits, so a 32-bit
  wasm plans 2000³ nodes), on the page's own thread: it works in server mode and while the
  worker is busy. app.js plans the text as it is edited (`planText`: once per text, the latest
  kept as `state.plan`), which the memory line, the time step the Settings tab's dt starts
  from, and the commands read; `files.js` (a `ModelFileCache` in the page and one in the
  worker) gets the model files it names, the visitor's or fetched beside the examples once
  each (by name; only names relative to the configuration and inside its directory, each
  segment percent-encoded: `modelUrl`, so a configuration reaches no other path or host),
  one at a time (chosen while a burst could stall `vibe-rations serve`), and remembers a 404. `files` are `[name, Uint8Array]` pairs of the model files `modelFiles(text)`
  names, as the solver takes them; a missing one throws, naming it. Up to a tenth of a second
  for a stencil design; the model files are copied into wasm once and kept there while the
  same ones (the same arrays by the same names) are planned (`held`), and read a piece at a
  time: plan once per text, not on every keystroke. A trap in `plan` or `bundle` (a
  `WebAssembly.RuntimeError`: a panic, whose message `lastPanic` gives, or the 4 GiB run out)
  is said in words ("too large for the page's WebAssembly (capacity overflow); it has been
  started afresh"), the files it held let go unfreed, and a fresh instance (the module
  imported again, `?instance=N`) takes the calls after (`guarded`). The shape: `config.js`'s
  doc comment.
- **The run planned before it is set up** (`planned(text, files, {abandoned})` in
  config.js; `Planning` and `Planned` in `web/src/lib.rs`, over `web/src/planned.rs`): a
  promise of `{info, underlay(plane, index), tracesNpy(), free(), pieces}`. Its survey of
  the model (every node of a whole grid's files) goes a depth at a time for 30 ms, then the
  page has a turn (a `MessageChannel` message), `pieces` of them, none where the same text
  and files were surveyed last (`lastSurvey`), and stops between them once `abandoned()`
  says another configuration took its place (rejecting with `abandoned`). It is what a
  set-up's `Simulator` (or a run server's run) shows before its first step, the model and
  all, with nothing set up: `info` as `Simulator.info` but for
  what only a set-up says, `underlay` as the server's `/underlay` sends it (none for a
  plane over 4096 × 4096 nodes), `tracesNpy` zeros. It shares `plan()`'s last plan of the
  same text and files, and reads the model files `held` keeps, made again when they change
  or after a trap. Its refusals are `plan()`'s, in the set-up's words, but two that carry
  `fallback`, for the set-up to decide: `"spheres"` (layers alone unphysical, which spheres
  may hide) and `"large"` (model files too large for the page's WebAssembly; a trap
  without model files is a plain refusal, in its words). Native tests in planned.rs hold it
  bit for bit to a set-up over every example and fixture (`docs/notes/page-forms.md`, "The
  model before Run is planned on the page"); `wasm.test.mjs` against a `Simulator` of the
  same build. remote.js's `load` is what calls it, on a run server's page, and frees it
  once: when another configuration, Run's start, an attach, the page going during Run or the
  solver's end takes its place; a refusal with `fallback` sets the run up on the server to
  show it.
- **The Plan tab** (`plan.js`): reads `state.plan` (app.js plans the text as it is edited)
  and renders it; one of another text (an edit whose model files are still on their way) is
  shown dimmed (`#plan-facts[data-pending]`) under `#plan-pending`, the memory line saying
  "planning", and the steps take no plan but the current one (`current()`); what it computes is Rust's: `browserMemory`, `estimateTime`, `commands`,
  `script` ("Copy all as script": the steps as a bash script, `settings::script`, run.sh's
  formatting). Its choices: mode (run, shots with more than one source, a gradient by
  strategy, the inversion with `[inversion]`), target (here, mac, devcontainer, server,
  ssh; a saved `ssh-gpu` reads as ssh with any GPU), the GPU (`gpu`: none, auto, cuda,
  opencl, commands()'s `gpu`), the CPU beside it (`cpu`, an inversion's), the host typed
  (`vibe-rations.command-target`), the profile (each place's own, its GPU's when one is
  chosen, until another is chosen: workstation, apple-laptop, devcontainer, gpu, apple-gpu
  for a Mac's), threads, out, observed (a gradient's traces, offered for the gradient
  modes; untyped, `mode` has no `observed`), quiet, keep awake (a Mac's); the target's `ram`,
  `cores` and `gpu_memory` are the profile's, so the run step warns of more memory than it
  has. "This browser" is a profile of its own: the speeds a 3D run here reached unpaced,
  the latest five per thread count in localStorage (`measuredSpeed`, at the run's stop;
  `storedSpeeds` keeps only {speed in 0.1–10⁵ Mcell/s, order 2–16 and even}),
  or, not measured yet, the README's browser on one thread or ten. On a page a run server
  served, its machine is offered too (`serverMachines`, config.js's `serverProfiles`,
  `settings::server_profiles` over `GET /api/info`): `this-server`, its CPU, and
  `this-server-gpu-N`, each GPU once by name with the drivers that list it, named short
  (`short_cpu`, `short_gpu`: "Run server, Xeon E5-1650 v3"), with its threads, memory and
  card's memory, at the speeds of its 3D runs of the work chosen (`work()`: run, gradient,
  inversion; any kind on the device when none of that work has finished) at the newest's
  order, the slowest to the fastest (`Timed::is_3d`: a 2D run's would time 3D runs several
  times too long, and a 2D plan is timed by 3D speeds as `estimate_time` caps them); with none on the device, "(not timed)" and the nearest
  built-in profile's speed (an Apple laptop's on a Mac, the dev container's on other ARM,
  else the workstation's; the consumer GPU's, or Apple's without doubles), which its
  `source` says in the time's notes. There the GPU choices its drivers don't list are
  disabled, saying why (`offerGpus`, once `gpu_search.finished`), a GPU chosen picks the
  card the driver lists (`placeProfile`: `--gpu` takes CUDA's first), the GPU bar is that
  card's (none where it has none), and the machine bar isn't shown twice beside the
  server's. A name is cut (…) inside the machine's words (`machine`) to the select's width
  less 40 px, measured in its font, again on resize (`shown`, a `ResizeObserver`), whole in
  the option's title. **Import run.json…** (`#plan-import-button`, 44 px, opening the
  hidden `#plan-import`; `importRun`) reads a run's `run.json`, `gradient.json` or
  `inversion.json` (told by their fields; config.js's `importedSpeed`,
  `settings::imported_speed`, which reads it with the server's own `machine::Ran::parse`)
  and keeps its speed in localStorage (`vibe-rations.imported`, one at a time) as a machine
  of its own, `measured` (`importedProfile`, `settings::imported_profile`: a CPU on its
  threads, or a GPU with the consumer GPU's or Apple's CPU beside it; "Measured (run.json,
  4 threads)"), chosen at once; `#plan-imported` says what was taken from what (`taken`:
  "35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json") with Forget it, and
  `#plan-import-error` why a file was refused, in words (not JSON, no fields, none of the
  three files', no speed: an older version's, 0 or less, out of 0.1–10⁵ Mcell/s, an odd
  order, no threads, a 2D run's). What the key holds that `believable` or `importedProfile` refuses is
  as good as nothing imported. A profile of its own, not the chosen machine's speed
  changed: a built-in profile's name and source cite the runs its figures came from, and
  a file names no machine. On a wide screen the sidebar widens to 440 px while the tab is
  open, as it does for the Settings and FWI tabs.
- **The commands** (`commands(input)` in config.js; `settings::commands`): steps `{group,
  what, command, warning?, script}` grouped prepare, plan, run, follow, fetch, for a mode
  (run, shots, gradient by strategy, invert with `cpu`) and a target (here, mac,
  devcontainer, server, ssh; host, port, gpu (`settings::Gpu`: none, auto, cuda, opencl; a
  boolean reads as none or auto), gpu_memory, ram, cores, dir), with example (the configuration is an
  example as served, `hooks.exampleText(file) === hooks.text()`: a Mac and the dev container
  run from the checkout's root, so it is `examples/<file>` there; without it their plan step
  says to put the file there; a bundle drops it), threads, out, quiet, keep_awake,
  run (a run on the server to follow), files (to copy over SSH), truth (a synthetic
  inversion) and plan (memory warnings on the run step: the machine's, and the GPU's for
  the way chosen). The GPU's flag (`--gpu`, `--gpu=cuda`, `--gpu=opencl`) goes on run, shots,
  gradient and invert lines alike, with `--cpu` on `invert --gpu` when asked (no `--worker`:
  the page invents no hosts); where main's code would refuse it or not take the card the
  line runs on the CPU and a warning says why (`on_the_gpu`: the dev container, CUDA on a
  Mac, a gradient or inversion on a Mac's GPU, which has no doubles, a gradient rebuilt
  backwards, since a GPU's replays checkpoints); an inversion that reconstructs is told the
  GPU replays checkpoints whatever reconstruct says. `--gpu` and `--shots` conflict with
  `--remote` (clap), so they, gradients and inversions go to a server over SSH in tmux. Over
  SSH the configuration goes to the top of the run's directory there (`rsync -aR dir/./file`,
  its model files `dir/./m/vp.npy`, `./` dropped: `normal`), is planned there, and runs in
  tmux as `{ JOB; echo $? > out/NAME/exit-status; } 2>&1 | tee out/NAME/output.log`, started
  only if neither that status nor the session (`-t =NAME`: tmux takes a name as the start of
  another's) is there, so run.sh run again waits instead of starting a second run; the wait
  fails with the log's tail when the status isn't 0. A test runs those remote halves with bash
  and stand-ins for tmux and vibe-rations (`Machine`), a failing run first; a
  server is started as `just remote-up` starts it, written out (run.sh needs no checkout),
  on the target's `port`, its `--threads` on its serve line, `docker run … IMAGE --threads N
  serve …`, kept to `just remote-up`'s and `just tunnel`'s lines by a test that reads the
  Justfile; its run's results come into `out/NAME` (`--out`). A gradient's or an
  inversion's run step says it reads observed traces no step makes (`observed_note`), unless
  a truth makes them. `script: false` marks steps for people only (tmux attach, the tunnel,
  list, fetch, cancel, and a gradient's run whose `observed` wasn't given, over SSH with its
  wait and fetch): a script of the steps (run.sh) leaves them out. The tests parse every vibe-rations line they generate
  with the real `vibe_rations::cli::Cli` (`just in` recipes and the image's arguments
  mapped to it) and `bash -n` every line and the commands nested in it.
- **The bundle** (`bundle(file, text, files, input)` in config.js, a Blob;
  `settings::bundle`): a zip written in Rust, stored without compression (decision D9), as
  pieces (`settings::bundle_pieces`, wasm's `Bundle`: the bytes written there and a layout
  naming the model files between them) that the page joins into a Blob with its own arrays,
  so neither the files (beyond the plan's `held` copy) nor the zip go into its 32-bit
  WebAssembly; CRC-32 eight bytes a step. Under a directory named
  after the run: the configuration, its model files at the paths it names (refused, as
  set-up refuses them, if missing or misshapen; outside its directory refused too),
  `run.sh` (bash, `set -euo pipefail`, the `script` steps of `commands(input)` for the
  target, the rest as comments; from the bundle's directory, or for a Mac and the dev
  container from the checkout's root, where it is unzipped) and `README.md` (how to run it,
  `Preview::summary`, what it writes, and how long with `input.profile`). Fixed 1980 dates,
  so the same files make the same bytes. Tests read the zip back by its central directory
  and CRCs, `unzip -t` it where there is one and `bash -n` run.sh. The Plan tab's Download
  bundle (.zip) makes it (`plan.js`, `downloadBundle`) from the steps chosen and the profile
  timed on (this browser's measured one as an object), the model files from `files.js`,
  as `<stem>.zip`; why it can't be made shows under it (`#bundle-error`).
- **What a way writes** (`written(plan, mode)` in config.js; `settings::written`): {total,
  runs, model}: `run` the plan's `disk.total`, `run --shots` that per source, `gradient`
  that and `disk.model` (grad_*.npy), `invert` `disk.model` alone (and inversion.json); the
  Disk card and the fetch line show it. A bundle's README says "a forward run's work".
- **Time estimates** (`profiles()` and `estimateTime(plan, mode, profile, watched)` in
  config.js; `settings::profiles` and `settings::estimate_time`): a range in seconds and its
  text ("20–25 min", "1 h 4 min – 1 h 17 min"; `settings::format_duration` never writes 60
  min or 90 s) for `run`, `shots`, a gradient by strategy or an inversion, on a machine
  profile: generic names only (decision D8), each speed measured at a stencil order and
  cited in a comment (the README's tables, `docs/notes`, the research log). The work is the
  plan's cell updates times forward-run equivalents (a gradient 4.5–5, rebuilt ×1.16,
  inside a surface ×1.25; an inversion's stages, preconditioner runs, a gradient per shot
  per iteration, and one line-search trial's forward run per shot in each stage's first
  iteration, the later ones' first trials being their gradient runs, or in every iteration
  with `memory = 0`: the plan's `guessed_steps`), at the profile's
  speed scaled to the run's order
  (`order_speed`: 220/160/130/105 Mcell/s at orders 4/8/12/16), capped at 30–70 on 2D grids,
  plus 0.2 s and 0.18 µs a node to set each run up on a CPU (an inversion's runs inside it
  too), and 1 s, 0.18 µs a node and 0.33 s for a GPU's start for a forward run on a GPU. On a
  GPU profile a gradient takes 5.0–6.1 of its forward runs' time (`GPU_GRADIENT_RUNS`, the
  research log's "Shots spread over workers and machines" and "Inversions on a GPU"), and an
  inversion's gradients and probes are there too, its receivers' runs on the CPU beside it;
  with `cpu` the shots fall greedily as `invert --gpu --cpu` gives them (`spread`, the CPU
  `shots::CPU_SLOWER` = 4 times slower), each round as long as its slower side. A gradient
  rebuilt backwards, or one on a profile without `doubles` (`apple-gpu`, the M1 Max's OpenCL
  682–700 Mcell/s), takes the host's speed (`host_speed`). The page may pass its own profile
  (the speed it measured here). Tests: the central Marmousi2 inversion's 40 minutes and the
  whole section's 68–69 s forward run on the dev container, the sphere's synthetic pair on a
  cloud container (0.4 s for the truth's shots, 11 s to invert), and on a GPU the central
  part's 30 iterations (1 h 34 min), 3 iterations (10:23, 8:11 with `--cpu`) and gradient
  (30.3–31.5 s) as the log timed them.
- **The list of examples** reads `exampleTitle(file) · formatCount(nodes) nodes · memory`
  (util.js; `sizeOf` in config.js, `size` in `web/src/lib.rs`): the texts are fetched one at a
  time after the first set-up (not in the page load's burst, which could stall `vibe-rations
  serve` before its pool was fixed), sized while no run plays (sizing may design a stencil: up to a tenth of
  a second on the page's thread), all at once when the list is opened; a model in files
  (whose speeds set the time step) gets its memory from the memory line once set up, the first
  one too (its text is the list's from `loadExample` on, so the estimate that comes before
  the list is sized is kept as its `peak`). Under
  the description (`describe`: the first paragraph), `#section-look` shows the example's
  `# Look for:` paragraph under the section: whole where the gather is beside the section
  (from 1200 px across), and on a phone its first clause alone (`#section-look-rest`
  hidden), on the first screen. `#example-look` has the whole in the sidebar on a phone,
  under the pictures, and from 861 to 1199 px, where the gather is under the section and
  the whole under the picture would push it off the first screen; from 1200 it steps aside,
  as there it filled the first screen and pushed the tabs below a laptop's fold. The section's title says what it shows in words (`sectionTitle`:
  "Explosion 2D · vertical velocity (vz) on the x–z plane", the example's name only while its
  text is unedited) and `#section-time` the time of the picture on the screen, the replay's
  too. The FWI tab offers `#fwi-load-example` (the sphere-inversion
  example) when its estimate is over the limit or the model is in files: first in the tab,
  saying why (`#fwi-instead-why`: "This inversion needs 4.75 GiB of memory; a browser gives
  one at most 3.88 GiB."), with Invert and Gradient disabled meanwhile, their titles saying
  why.
- **Draw nothing nobody sees:** the page sends `live: false` while it is hidden
  (`visibilitychange`) as well as with Live pictures off, and a `view` without a gather
  while the gather panel is hidden (under two receivers). A `frame`'s speed is the run's own
  pace over the last few seconds, its pictures and the waits for messages between chunks
  included (a pause isn't), so the time left it gives is honest (`scheduler.test.mjs`).
- **One loop at a time** (`scheduler.js`): `load`, `run`, `pause`, `invert`,
  `stopInversion` and `resumeInversion` bump a generation, and a loop goes on only while the
  generation and the object it steps are its own, checked after every await; every call
  into WebAssembly for a picture happens before its first await. Running stops an inversion
  and inverting pauses a run. A redraw draws only the run its view was asked for: a load
  handled while it waits for its tick sets up a run the page will send its own view for (in
  the old one a plane could be off the new grid). Keep it so when adding a handler, with a
  test in `scheduler.test.mjs`.
- **The inversion in a worker of its own** (D13; `startInverter`, `inversionSolver` in
  app.js). A unit of an inversion (a shot, the start, an iteration) is one call into
  WebAssembly that its worker hears nothing during, seconds to minutes; so in the browser
  each `invert` starts a worker of its own (`worker.js?threads=N&for=inversion`, N from
  `threadsFor(start)`), given the FWI tab's latest `inversionView` first. fwi.js posts to
  `inversionSolver`, which sends `invert` there, `stopInversion`, `resumeInversion`,
  `inversionView` and `modelNpy` to that worker (to the run's while there is none, which
  answers that there is no inversion), and `estimate` to the run's. That worker's `ready` is
  ignored (`onInverter`) and a broken one is dropped, the inversion said to have stopped;
  the next inversion starts another. One still runs at a time: an inversion started or
  resumed pauses the run (`ask("pause")`), and Run posts `stopInversion` there, which takes
  after its unit while the run already steps; the status line follows whichever was asked
  for last (`state.lead`), so the inversion's late "stopped" doesn't overwrite "Running".
  A set-up (`load`) ends it at once (`dropInverter`, FWI tab cleared), where the shared worker
  used to finish the unit first; so does switching solvers. With the server's solver all of
  it goes to the server, as before. `robust.test.mjs` holds the inversion's worker up for
  ten seconds and steps the run meanwhile.
- Logic worth testing goes in Rust: `settings/` (natively tested) for anything about the
  configuration's text or the commands, `view.rs` and `image.rs` for pictures. The
  JavaScript only wires.
- **Layout beside the controls:** the sidebar (320 px, 400 from 1600 px across, 440 with the
  Settings, FWI or Plan tab open from 1100, read from `main`'s `data-tab`, which `showTab`
  sets: keyed on a `:has()` over `main`, every style recalculation while a run drew took 4.5
  times as long, `docs/notes/page.md`'s "The page's look, refreshed") is a column three times a laptop's window, so from 861 px across
  the pictures stay in view as it scrolls (`.views.stays`, position sticky), set by app.js's
  `keepViews` while `#views` fits in the window; taller, they scroll, or their foot would
  only show at the page's end. **A sphere's row is a card where it can't fit**: the model's
  fieldset is a container (`container-type: inline-size`), and up to 600 px `#spheres`'s
  and `#layers`'s rows become grids of four cells, each named by a `::before` (the names
  are style.css's, by column: change them with the table's columns), the header kept for
  screen readers; the receivers' lines and points so under 440 px. A table of five
  columns or fewer fits the sidebar as it is.
- **Axes' room:** `plot()` (plot.js) leaves as much room left of a picture as its y labels
  and title take, at least 48 px (`LEAST_LEFT`, so a paused run's play button stays off the
  picture) and at most `MARGIN.left`, which `fitHeight` assumes; so a picture's place on its
  canvas is what `plot()` returns, never the margins. Tests take it from the `?debug` hooks
  (`window.__vr.picture()` for the section, `.gather()` for the gather).
- **Dark pages:** the page draws in `dark` while its theme is dark and in `classic`
  otherwise, and draws again when it changes (a `view` and an `inversionView` with the new
  map, the axes, scale and key in the new colours). The theme is `data-theme` on the root
  element, `light` or `dark`, which style.css's tokens follow (never `prefers-color-scheme`
  itself): the header's Theme list chooses it (kept in localStorage as
  `vibe-rations.theme`), or "auto" follows the system's. `theme.js`, a classic script ahead
  of the stylesheet, sets it before the page paints, so a dark choice never flashes light;
  app.js's `applyTheme` follows the list and the system from then on. A new colour that
  depends on the theme goes under `:root[data-theme="dark"]`. The dark tokens in style.css keep
  WCAG AA's 4.5:1 on `--panel` and `--bg` (`--accent-fill` is a button's red under white
  text); smoke.test.mjs computes the ratios, and the section's luminance, light (its
  lightest hundredth) and dark (its mean).
- **Colour maps:** `Simulator.section(field, plane, index, gain, map)`, `gather(component,
  rows, map)` and `Inverter.picture(…, gain, map)` take `"classic"` (the default when left
  out), `"dark"` or `"grey"` (`image::Map`; `colourMaps()` and `lut(name)` in config.js
  describe them, and the server takes `?map=`). On a screen the model shows under a section
  as lightness, darker where faster on classic and grey, lighter on dark (`faster`), fading as
  the wavefield grows; the command line's PNGs keep their exact colours (`image.rs`).
  `ticks(clip, "sqrt" | "linear")` labels a colour bar: sections are `sqrt`, an inversion's
  signed pictures `linear`. Under the section, `#section-legend` (once there is a clip) is the
  map's `lut` as a bar, `#legend-ticks` from `ticks`, and `#legend-caption` saying what red
  means for the field (positive: +x, +y, down for vz, compression for p); `#key` lists the
  marks and shades the picture shows (plot.js's `MARKER` paths for the source and receivers,
  outlined as on the picture: the yellow star in a dark rim, 3:1 on any picture where yellow
  alone is 1.8:1 on white, receivers in the panel's colour; receivers closer than `MARK_GAP`
  are thinned evenly, `spaced`, the line's ends kept,
  and `colourMaps()`'s `layers` and `fastest`, `Map::over` at snapshot.rs's `LAYER_SHADE` and
  `1 - FASTER_DARKER`, for the absorbing layers and faster rock).
- `just in unit` runs the web crate's tests; `just in lint` also runs clippy on the
  `wasm32-unknown-unknown` target. A change to the page gets a check in
  `web/e2e/smoke.test.mjs` (or a unit test in `web/test/` for a pure module).
- Examples in `examples/` appear in the page's menu automatically, `explosion-2d.toml`
  first (`build.sh` puts it at the head of `examples/index.json`), and say what to watch
  for in a `# Look for:` paragraph of their first comment block (`tests/examples.rs` and
  `settings/transforms.rs`'s `every_example_says_what_to_look_for` check), which the page shows. Keep them small enough for a browser: a few million cells. An example's `[model.files]` (paths relative to it, no
  `..`) are copied next to it by `build.sh` and fetched by the worker (`modelFiles` in
  `worker.js`, `ModelFiles` in `web/src/lib.rs`); one whose files are missing is left out of
  the build. Prefer sections, (nz, nx), to whole grids: they are ny times smaller to fetch.
  Both images' `marmousi2` stages (web/Containerfile's and the solver's `Containerfile`,
  the same instructions) fetch and convert Marmousi2 for its three examples, and a fetch
  that fails fails the build.

## Threads

The threaded build fails in subtle ways; `docs/notes/page.md` ("Threads in the browser")
lists the four requirements and what each looks like when it's missing. In short: nightly
`-Z build-std` with atomics, explicit shared-memory and TLS linker flags, the rewritten
import in wasm-bindgen-rayon's worker
helper (`build.sh` checks it), and the COOP/COEP headers. Pins live in `web/build.sh`,
`web/Cargo.toml`, the three Containerfiles, the Justfile (static-web-server) and `ci.yaml`;
`just lint` fails when they disagree.

## Deploying

- `web/Containerfile` (built from the repository root) produces the image; the build stage
  runs on the build platform and the serving stage only copies files, so multi-arch needs no
  emulation. Check a local build with
  `docker build -f web/Containerfile -t vibe-rations-web:dev .` and run it with
  `--read-only --user 65534:65534 --cap-drop ALL -p 127.0.0.1:8099:8080`.
- `.github/workflows/publish.yaml` pushes `ghcr.io/<owner>/vibe-rations-web` outside pull
  requests, beside the solver's image: `latest`, `main` and `sha-<commit>` from `main`, and
  `v<version>` for a release, which `just release <version>` starts (on the host); the
  GitHub release follows once both images are pushed.
- `deploy/kubernetes/` is a Kustomization in the maintainer's homelab style (Gateway API
  `HTTPRoute` to the `external` and `internal` gateways). Set the hostname and image tag;
  it needs no secrets or storage.
- Whatever sits in front must keep the `Cross-Origin-Opener-Policy` and
  `Cross-Origin-Embedder-Policy` headers, or visitors get one thread.
