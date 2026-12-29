# vibe-rations

A 3D elastic seismic wave simulator in Rust, built as the forward engine for elastic full
waveform inversion (FWI).

It solves the isotropic elastic wave equation in velocity–stress form on a staggered grid
(Virieux 1986; Levander 1988; Graves 1996), eighth order in space by default (any even order
from 2 to 16) and second order in time, with convolutional PML absorbing layers (Komatitsch &
Martin 2007) and a free surface. The update loops run in parallel with rayon, in bands of rows
marching up through the planes, and on x86-64 CPUs with AVX2 in a copy compiled for it (see
"Speed").

Citations use the keys of [`docs/references.bib`](docs/references.bib); the
[research log](docs/research-log.md) records the experiments behind the design, for the
paper this simulator is meant to support.

The [report](report/README.md) states the method, verifies it against analytic solutions
and published work, and teaches the program's use. `just in report` builds its PDF
(`report/build/vibe-rations-report.pdf`) from results committed with the commit and the
commands that made them, and the `Report` workflow keeps the PDF of every pull request and
every push to `main` as an artifact.

```
step   1783/1783  t 2.5000 s  peak |v| 2.447e-3 m/s  200 Mcells/s  0s left
```

## Getting started

Development happens in the dev container (`.devcontainer/`): Rust 1.99.1, `just`, and a
cargo cache and build directory in volumes. Open the repository in VS Code or RustRover and
reopen it in the container, or open a shell in it from the host:

```bash
just dev
```

Then, in the container:

| Command | Does |
|---|---|
| `just unit` | Unit tests, the CLI tests and the examples check (seconds) |
| `just physics` | Whole simulations against analytic answers, printing misfits (~20 s) |
| `just test` | All tests, optimised |
| `just lint` | rustfmt and clippy with `-D warnings`, and a check that versions pinned in several files agree |
| `just ci` | Lint, then all tests: what must pass before a commit |
| `just plan <config>` | Plans a run without setting it up, however large: grid, time step, accuracy, warnings, the memory of each way to run it, what it writes (see "Memory"); `--json` for programs |
| `just check <config>` | Sets a run up without running it (allocating it): grid, time step, accuracy, memory |
| `just memory <config>` | The memory a run needs, part by part, without setting it up (see "Memory"); `--gradient` or `--invert` for those runs |
| `just remote-up <host>`, `just tunnel <host>` | On the host: start the solver server on a remote machine, and reach it (see "Remote runs") |
| `just release <version>` | On the host: release a version (see "Releases" below) |
| `just run <config>` | Runs a simulation; `--shots` fires the sources one at a time, into `shot-NNN/`; `--gpu` steps it on a GPU (see "Speed"); `--slabs N` splits the grid along x into slabs stepped side by side, the same traces bit for bit (a prototype) |
| `just gradient <config> <observed>` | The misfit gradient for $v_p$, $v_s$ and $\rho$ against traces in `<observed>` |
| `just invert <config>` | Inverts observed traces for the model with L-BFGS, as `[inversion]` says |
| `just gathers <manifest> --out <dir>` | Turns ocean-bottom receiver gathers (SEG-Y) into an inversion's shots by reciprocity (see "Ocean-bottom data") |
| `just web` | Builds the web app into `web/dist` |
| `just mac` | Builds the command line for macOS on Apple silicon into `out/mac/vibe-rations` |

```bash
just run examples/explosion.toml
```

From the host, `just in <recipe>` runs any of these in the container without opening a
shell (`just in ci`). `just dev down` stops the container and keeps its volumes.

**Natively on a Mac.** The container is a Linux VM with the CPUs and memory its engine gives
it (Colima's default is 2 CPUs and 2 GiB; ours has 4 and 8). For long runs and inversions,
`just in mac` cross-compiles the command line for macOS on Apple silicon (zig links it, so
nothing is installed on the host), and the host runs it with all its cores and memory:

```bash
just in mac
out/mac/vibe-rations invert examples/marmousi2/central.toml
```

It is ad-hoc signed by the linker and needs macOS 11 or later. On macOS, `run` and `invert`
check a run against the memory `vm_stat` reports free or reclaimable, as they check
`MemAvailable` on Linux.

**On any other machine** (a workstation, a GPU server reached over SSH: where the web page's
Plan tab and its bundles' `run.sh` call `vibe-rations`), install the command line from the
checkout with Rust's `cargo`, onto `~/.cargo/bin`, which must be on the `PATH` that a
non-interactive SSH shell gets too:

```bash
cargo install --locked --path .   # --gpu included: it finds CUDA on the machine when it runs
```

**Releases.** `just release 0.2.0`, on the host with `main` checked out as it is on GitHub,
sets the version in both crates and commits that, then makes a signed tag `v0.2.0` whose
message is the release's notes: a line for each pull request merged since the last release,
opened in your editor to tidy. It then pushes both. The Publish workflow
(`.github/workflows/publish.yaml`) builds the two images under the version,
`ghcr.io/vehagn/vibe-rations-web:v0.2.0` and `ghcr.io/vehagn/vibe-rations:v0.2.0`, and makes
the [GitHub release](https://github.com/vehagn/vibe-rations/releases) from the notes once
both are there. A version with a suffix, such as `1.0.0-rc.1`, is a pre-release.

Working on the code with an agent: [AGENTS.md](AGENTS.md) has the conventions,
[docs/notes](docs/notes) the notes behind the numerics, and `.claude/skills/` has task guides.

## Web app

The same solver, compiled to WebAssembly, runs in the browser: pick an example or edit its
TOML, run and pause, and watch a section of any field on any plane while the gather fills in.
The page opens on the 2D explosion, which plays by itself (opened in a tab behind another,
once it is looked at); so does any example this small (2D,
or under $5 \times 10^8$ cell updates), unless the browser asks for reduced motion or the
address has `?autoplay=0`. Small runs are paced to play over about 8 seconds (60 pictures a
second at most) rather than flash past; one that takes longer by itself isn't slowed, and with
**Live pictures** off they run flat out. A play button sits over the section before a run
starts (in its corner, off the picture, once it is paused), Space starts and pauses, and on a
phone a bar at the bottom of the screen keeps play, progress and time at hand. While a run is paused, or once it is done, a scrubber under the section goes
back through its pictures (the time, step and a line across the gather follow it) and
**Loop** plays them round; Run or Resume goes back to the run as it stands. The page keeps
about 256 MB of sections, every other one once that is full, so the whole run stays covered;
they are the section's values, so a change of gain or colours recolours them, and another
field, plane or position starts them afresh. On a dark page (the system's dark mode, or
**Theme** in the header set to dark; it can also hold the page light) the pictures are drawn in
a dark colour map, blue and red out of the panel's own colour, rather than the command line's
blue, white and red.

The solver sends the page values, not pictures, and the page colours them: on the GPU through
WebGL2, at the screen's full resolution, or, without WebGL2 (or with `?gl=0`), through its own
WebAssembly in the same colours. So the gain and the colour map change the picture at once
without asking the solver, and the pointer over the section reads out where it is, the
field's value there and $v_p$. The gather is drawn on the page from the traces too: by offset
from the source where the receivers lie evenly along a line, each trace scaled to its own
peak, to one scale for all (true amplitude) or by automatic gain control, as colours, wiggles
or wiggles with their positive lobes filled. A click on a trace plots it against time under
the gather. A 3D run can also be seen in 3D (**Plane**, **3D**, where the browser has
WebGL2): the three sections through one point, as slices in a box that a drag turns (or the
arrow keys; a double-click sets it back), coloured on one scale, with the sources and
receivers where they are. A click on a slice moves the other two through the point clicked,
three sliders move each, and the pointer reads out $x$, $y$, depth and the value there.
**Show** adds the particle speed $|v|$ through the whole volume, in front of the slices
(**Slices + |v|**) or alone (**|v|**): each block of nodes' largest speed, nearly clear where
it is slow, so the wavefronts show as shells; the gain makes it stronger. Turning the box
asks the solver for nothing. **Picture** shows the wavefield over the model in shades of grey
(**Wavefield**), the model itself, $v_p$, $v_s$ or $\rho$ in viridis over the whole model's
range, with the absorbing layers' edges dashed (**Model**), or the wavefield again with the
model's interfaces outlined (**Both**). The outlines are where the grid has the interfaces,
between the nodes where the model jumps, steps and all, on a plane or on the 3D view's
slices. Under the run's numbers a small line plots the largest velocity anywhere on the
grid over the run, on a logarithmic scale, the sources' time shaded. Once the sources are quiet
the waves can only spread and fade, so a peak that climbs ten times past the sources' or 30
times past the quietest since is flagged as a run that looks unstable, in words and in
another colour, usually long before the solver stops it as blown up. On a screen wide enough (1200 pixels and more) the gather sits beside the
section, so both are on a laptop's first screen. The list of examples gives each one's
size ("Explosion 2D · 6.8 k nodes · 1.19 MiB"; the memory of one whose model is in files
once it has been set up), and an example says what to look for in its run (its `# Look for:`
paragraph; on a phone its first words come under the picture). The section's title says what
it shows in words, "Explosion 2D · vertical velocity (vz) on the x–z plane", and the time of
the picture beside it.
The visitor's computer does all the work, in a Web Worker; the server only hands out files,
so it costs next to nothing to host. **Open files…** (or a drop anywhere on the page) takes
your own configuration (`.toml`) and its model files (`.npy`, matched to the paths it names by
their file names; others are left): it is set up as an example is, listed under "Yours", and
nothing of it is sent anywhere. Model files opened over an example take its own's place, and
the run is set up again from them, until the example is chosen again or **Forget them**.
**Copy link**, under the configuration's text on the **Settings** tab, puts the configuration
in the page's address (after `#config=`, compressed as raw DEFLATE by the browser's own
`CompressionStream` and written in base64url; a hash isn't sent when the page is fetched)
and copies that link. Opened, it puts the same text in the editor and sets it up as an
opened file is, listed under "Yours" as `shared.toml`; on a page `vibe-rations serve`
serves too, planned on the page, and **Run** sets its run up on that server. One the page
can't plan, which the server would set up to show it, waits for **Apply** ("From a link,
not set up yet"), since whoever sent the link chose its size and the server's memory is
shared. A link
can't carry model files: whoever opens it opens them with **Open files…**, and Copy link
names them. A link that is damaged, isn't UTF-8 text or would unpack to more than 1 MiB is
refused in words, and the page's example is set up instead. A configuration that doesn't
read says why under its text, at the first mistake the reading meets ("Line 22, column 1:
unknown field `durationx`, …", the line and column the editor shows, counted in
characters), which needn't be the first in the text: a mistake of TOML's grammar is found
before any of meaning, and tables and keys aren't read in the order they are written, so
once it is fixed the next may be above it. It is said once typing
has rested a second, so it neither interrupts a word half-typed nor moves the caret;
**Show** selects that place in the text. The
**Plan** tab's **Download bundle (.zip)** takes a run away: the
configuration, its model files at their paths, `run.sh` with the steps chosen, and a README of
its plan, what it writes and how long it takes.

The configuration's TOML is the whole story, and four tabs work on it:

- **Run**: run, pause, run again once done, the section (with its colour scale, what red
  and blue mean for the field, and a key to the source, receivers, absorbing layers and
  faster rock), the gather, the run's grid and accuracy, downloads: the picture as a PNG
  drawn at twice the screen's pixels with its title, scale and key; the replay as a WebM
  video, as Loop plays it (where the browser records canvases: Chrome, Edge, Firefox); and
  the gather's traces as `.npy`. With **Click moves the source** on, a click on the picture
  (or on a slice of the 3D view) puts the nearest source there, on the nearest node clear of
  the absorbing layers, writes it into the TOML and sets the run up again. A 2D run says so, shows
  its $x$–$z$ plane alone (in the FWI tab's pictures too), and marks $v_y$ as SH (still
  unless a force along $y$ drives it).
- **Settings**: the common settings as controls that write into the TOML, keeping its
  comments: grid points and spacing, duration, a Courant fraction or a fixed $\Delta t$,
  stencil order, Taylor or optimised coefficients, the time-dispersion transform, absorbing
  layers, free surface (and with it the side layers' plain damping, `pml_sponge`, and
  `surface_slope`), record interval, the results' directory (empty for `out`), each source's
  position, wavelet and mechanism (an
  explosion, a force, a double couple's strike, dip, rake and $M_0$, or a moment tensor's six
  values, each size named with its unit, which the wavelet sets: a Ricker's peak moment rate
  or force, a Gaussian's final moment or impulse; per metre in 2D), the receivers (what
  they record, their lines and points, and how many there are in all), the snapshots a run
  writes (each a card: field, plane, where along its normal, interval, PNG or `.npy`, and
  the PNGs' clip, empty for each snapshot's own), and the model's layers, how their
  interfaces meet the nodes (band-limited or at the nodes), and spheres, each with its
  quality factors `qp` and `qs` (empty where nothing is lost that way; an empty `qp` shows
  the $Q_p$ it runs at, $\tfrac34 (v_p/v_s)^2 Q_s$, the most a `qp` may be, cut to a whole
  number), and, where the
  model attenuates, `[attenuation]`'s relaxation mechanisms, band of constant $Q$ and the
  frequency the speeds are given at, each empty for its default, which is said in numbers
  under them (the **FWI** tab's Gradient and Invert take a model that attenuates,
  replaying checkpoints, as `gradient` and `invert` do, its quality factors held or among
  the unknowns); a **2D** switch
  makes the run the $x$–$z$
  plane through the sources, with the time-dispersion transform off (a 2D trace's tail never
  ends: below, "2D runs"), and back (with the nodes across $y$ it had, or as many as the
  smaller of $x$ and $z$, at least as many as leave room between the absorbing layers, every
  $y$ in their middle, and the transform on again), taking the **FWI** tab's true model along.
  Each field is named in words, with an ⓘ button that shows a line under it saying what it
  does, its default and when to change it (closed at first; a screen reader hears it with
  the field; a command-line flag in it isn't broken across lines). An empty Courant fraction says under it what it runs at ("Empty: 0.3, the
  default at order 8 with the time step's error kept"). **Accuracy** at the top says what
  the Plan tab says, in words: whether the grid samples the waves enough, just enough or too
  coarsely, as points per shortest wavelength against what the order and coefficients need.
  Every field of a layer, sphere, receiver line or point is named for its row and column
  ("Layer 2, vp (m/s)", "Remove layer 2"), and in the sidebar or on a phone each is a card;
  **Add a line** puts receivers along $x$ on the surface, one per node between the side
  layers (in an inversion, half the stencil's nodes further in, where none reads a value
  the layers damp), **Add a point** one above the middle, and the last line or point
  stays; a row,
  card or stage removed from the keyboard leaves the focus on the one now in its place,
  and one added from the keyboard leaves its Add button, which keeps the focus, in view.
  Another **Mechanism**
  takes the source's own place in the TOML with the same size, as the same source where it
  can say it (an explosion or a fault as its moment tensor, to seven figures), else as a
  force down or a vertical strike-slip fault along $x$; a source with none, or two, which a
  run refuses, says so, shows those it gives and has none chosen, so that any one can be
  taken alone with its own size. Under a finger the Settings and FWI tabs' controls are 44 px across
  at least. An edit the configuration refuses (7.5 nodes, 2.5 iterations) is said at the
  top of the tab it was made on, Settings or FWI, and its field shows what the TOML holds
  again.
  Edits show **Apply**/**Revert** until applied
  (edits to the inversion alone need none, and **Revert** keeps them); the memory line follows
  them, planned on the page's own thread as `vibe-rations plan` plans (model files and all),
  and says why when the configuration as typed can't run. After a configuration that fails to set up, **Revert** sets up the last one that
  worked, with its example and file name.
- **FWI**: an inversion of synthetic data. The configuration's model is where it starts, a
  true model (TOML layers and spheres; by default the start with a faster sphere below the
  sources, losing as the rock there does) makes the observed traces, and each source is a shot. Its fields are `[inversion]`'s,
  each named in words with an ⓘ as the Settings tab's are: what to invert for (`qp` and
  `qs` too where the model attenuates), the misfit,
  the iterations or the stages (`[[inversion.stage]]`, a card each with its low-pass corner,
  iterations and misfit; **Add a lower stage** puts one first below half the first one's
  corner, or half the sources' dominant frequency, and the last one taken out gives its
  iterations back; a stage's mutes stay as the TOML has them), and folded under them the
  steps remembered, each step's largest change
  and each parameter's step factor (`[inversion.scale]`, gone once every factor is 1 again),
  the balancing, the division by the illumination with its floor and the runs from the
  receivers (both shown only with it), the depths the model is held fixed above and below,
  the bounds, and whether the gradients rebuild the forward wavefields or replay them (by
  machine, left out: rebuilt here, where the inversion runs alone on a CPU, but replayed
  where the model attenuates, as a step that loses can't be taken back, which the line
  under it says then). **Gradient** computes the misfit and gradient at the
  start, **Invert** runs L-BFGS; the page shows each iteration's misfit, as a table and a chart,
  and the model, its update, the true update and $-\nabla\chi$ for $v_p$, $v_s$ or $\rho$ on any
  plane, and for $1/Q_p$ and $1/Q_s$ where the start or the true model attenuates (**Download**
  gives a quality factor as $Q$, as model files take it). In the browser it runs in a worker of its own, so the Run tab answers while it
  computes. `examples/sphere-inversion.toml` takes about a minute in a browser. A gradient needs
  about 25 times a forward run's memory, and a browser gives WebAssembly 4 GiB, so larger
  inversions belong on a run server (below); for one over the limit, or with its model in
  files (which the browser's inversions can't read), the tab says so at its top, holds
  Invert and Gradient back, and offers to load the sphere-inversion example instead.
- **Plan**: the configuration as it is edited, planned without setting it up, whatever its
  size (one far beyond a browser too), as `vibe-rations plan` plans it: **Accuracy** (points
  per shortest wavelength against the minimum for its order and coefficients, to two
  decimals where one would round a grid under the minimum up to it, the time step
  as a share of the stable one, the steps, the waves and the grid), **Memory** (a bar for
  each place it could run: this browser (a forward run, as the page sets it up), the page's
  run server, the machine chosen, and the GPU chosen with what the way chosen holds on it
  (a forward run's wavefield, a gradient's forward and adjoint runs, an inversion's gradient
  a shot at a time; on the run server that served the page, its own card, and none where it
  has none); red where it doesn't fit), **Time** (a range on the machine chosen:
  a workstation CPU, the dev container, an Apple-silicon laptop, a consumer GPU through CUDA
  or OpenCL, an Apple-silicon laptop's GPU through OpenCL, this browser at the speed its
  own 3D runs reached, kept per thread count, or, on a page a run server served, that
  server's own CPU and each of its GPUs, named short ("Run server, Xeon E5-1650 v3",
  "Run server, GTX 1080"), with its threads and memory, at the speeds its 3D runs of the
  way chosen reached at their order (a 2D run's, its rows too short to keep threads busy,
  times nothing), the slowest to the fastest of the latest (`GET /api/info`,
  "Remote runs" below; a gradient's from forward runs until one has finished), or, before
  any has, "not timed" and timed as the nearest profile is, which the time says in words;
  or a machine measured elsewhere: **Import run.json…** takes the speed a run's `run.json`,
  `gradient.json` or `inversion.json` records, at its order, on its threads and loops or
  its GPU, as a machine of its own, "Measured (run.json, 4 threads)", chosen at once and
  kept in the browser until **Forget it**; a file that isn't a run's (one cut short),
  records no speed (an older version's, 0 Mcell/s) or is a 2D run's is refused, saying why;
  a gradient on a GPU taking 5.0–6.1 of its
  forward runs' time, as the research log measured, and `invert --gpu --cpu` giving the CPU
  its share of the shots at its measured 4 times slower) and **Disk** (what
  the way chosen writes: a forward run's files, once or per shot, with a gradient's three
  arrays, or the model an inversion ends with; and what comes back from another machine).
  Choose the way to run it
  (a forward run, each source as a shot, a gradient by strategy, the inversion; a way that
  can't run is greyed out, saying why, as a gradient rebuilt backwards is where the model
  attenuates) and where
  (this computer, a Mac natively under `caffeinate -i`, the dev container, a run server,
  over SSH in `tmux`) and the GPU (none, any, NVIDIA's through CUDA, any through OpenCL:
  `--gpu`, `--gpu=cuda`, `--gpu=opencl`, on forward runs, gradients and inversions alike,
  and for an inversion the CPU taking shots beside it, `invert --gpu --cpu`; on the run
  server that served the page, only those its drivers list), and it lists
  the steps, grouped prepare, plan, run, follow and fetch, each with a Copy button and its
  warnings (more memory than the machine or the GPU has, a gradient rebuilt backwards
  stepping on the CPU since the GPU replays checkpoints, a Mac's GPU taking forward runs
  only, having no double precision), and copies them all as a bash script.
  `--gpu`, `--shots`, gradients and inversions can't go through a run server, so for one
  they go over SSH. Over SSH the configuration is copied to the top of the run's directory
  there (`vibe-rations/<name>`), its model files at their paths beside it, and planned there
  (that machine's memory; a `vibe-rations` missing from its `PATH` shows at once); the run's
  output and exit status stay in `out/<name>/output.log` and `exit-status` there, the wait
  fails with the end of that output if the run failed, and the steps run again wait for the
  run already started instead of starting another. A run server is started as `just
  remote-up` starts it, written out, so the steps need no checkout, on the port given, with
  `--threads` on the line that starts it; its run's results come back into `out/<name>`, as
  over SSH, and a line naming the run (`"${id:?…}"`) copied into a shell that didn't start it
  says so (`vibe-rations remote HOST list` shows the ids). A gradient or an inversion reads
  observed traces no step makes: its step says so, and a gradient's run is left out of a
  script until its traces' directory is named (File and flags, Observed traces). A Mac or the
  dev container runs from the checkout's root, so an example as the page serves it is named
  `examples/<file>` there; edited, or the visitor's own, its plan step says to put it there.
  The page's own run on its server can be followed or fetched. For the inversion it gives its start and
  truth as two files with the same time step, layers and coefficients, and the commands that
  make the observed traces from the truth and invert them (`run --shots`, then `invert`),
  which give what the page gives.
  The steps, times and memory come from `web/src/settings/` (`commands`, `script`,
  `estimate_time`), natively tested: the page only shows them.

```bash
just in web     # build web/dist in the dev container
just serve      # on the host: http://localhost:8088, with the production server and headers
```

Without Docker, `node web/e2e/serve.mjs --port 8088` serves `web/dist` with the same
headers (`--plain` without the isolation ones). The page has tests of its own, outside the
dev container, which has no Node: `just web-test` runs Node unit tests of its helpers and of
what the WebAssembly hands it, and `just web-e2e` also drives the built page in headless
Chromium through Playwright (installed globally: `npm install --global playwright@1.63.0`,
then `playwright install chromium`); `just web-check` type-checks the page's files marked
`// @ts-check` with TypeScript's compiler (`npm install --global typescript@6.0.3`). The tests check threads, a run, a pause, its replay, errors,
the commands, a phone's width, the list of examples and every example, and what has gone wrong before (quick presses, a solver
that dies, files that don't arrive), with screenshots in `web/e2e/out/`. CI runs both when
the page or the solver changes.

When the page is cross-origin isolated (the server sends `Cross-Origin-Opener-Policy:
same-origin` and `Cross-Origin-Embedder-Policy: require-corp`), the solver runs rayon on Web
Workers, as many as the run is worth: one for a run under 65,536 nodes, where handing a
step's parts between threads costs more than they gain (the 2D examples ran 3–10 times slower
on four threads than on one), else a thread per part of its step (bands of four rows across
$y$ in 3D, sixteen rows in 2D), at most one per 16,384 nodes and one per core; the solver is
started again when a configuration wants another number. Otherwise it runs on one thread. A
solver that breaks (WebAssembly that traps) is replaced by a new one, which sets up the
configuration again. `?threads=N` fixes the number, and `?example=layered` picks an example. An example starts on the plane, field and position of its
first snapshot (`layered`: $v_z$ at the surface), the $x$–$z$ plane through the source
without one. Measured on a 10-core Apple Silicon Mac with the explosion
example: one thread 51 Mcell/s, ten threads 234 Mcell/s. The 2D examples (`explosion-2d`,
first in the list, `layered-2d` and `marmousi2-2d`) take from 6 million to 160 million cell
updates: seconds even on one thread.

An example may take its model from `.npy` files (`[model.files]`): `web/build.sh` copies them
next to it, and the page fetches them, so the browser, which has no files, gets them as the
command line would. An example whose files aren't there is left out of the build: the
Marmousi2 ones until `just in marmousi2` has made theirs, which both images' builds make for
themselves ("Marmousi2"). Served by `vibe-rations serve`, the page uploads them to the server
with the configuration.

**Hosting.** `web/Containerfile` builds a 4 MB image: static-web-server, non-root, read-only
root filesystem, with the headers above (`web/sws.toml`). Every file is revalidated on each
load (`no-cache`), `mode.json` too, so the page asks again whether a run server served it:
one address can serve the static page one day and a run server the next. GitHub Actions publish it to
`ghcr.io/vehagn/vibe-rations-web` for amd64 and arm64 (`.github/workflows/publish.yaml`):
tagged `latest`, `main` and `sha-<commit>` on every push to `main`, and `v<version>` for a
release (see "Getting started"). `deploy/kubernetes/` has a Kustomization with a
Deployment, Service and Gateway API HTTPRoute; set the hostname and the image's tag, then

```bash
kubectl apply -k deploy/kubernetes
```

The threaded build needs a std built with atomics, so it uses a pinned nightly toolchain
(`-Z build-std`) next to the stable one; the single-threaded build stays on stable.

## Configuration

A run is one TOML file; `examples/` has annotated ones, each saying what to watch for in a
`# Look for:` paragraph. Unknown keys are errors, so typos don't pass silently. Positions
are in metres from the first node, $z$ points down, and with a free surface $z = 0$ is the
surface.

| Section | What it sets |
|---|---|
| `[grid]` | `points = [nx, ny, nz]` (`ny = 1` for a 2D run, below), `spacing` (one value or `[dx, dy, dz]`) |
| `[time]` | `duration`; `dt`, or `courant` (fraction of the stability limit; by default 0.85, or 0.3 at orders above 4 without `remove_time_dispersion`) |
| `[scheme]` | `order` of the spatial derivatives: 2, 4, ..., 16 (default 8); `coefficients`, `optimised` (default) or `taylor`, and `optimised_for` (points per wavelength to optimise for; by default the run's own); `remove_time_dispersion` (default true): take leapfrog's time error out of the traces. See "Accuracy" |
| `[boundary]` | `pml_width` (default 20 nodes), `free_surface` (default true), PML tuning; `surface_slope` (default false): sources and receivers near the free surface continue the mirrored fields with their slope (see "Accuracy") |
| `[[model.layer]]` | Horizontal layers: `top` depth, `vp`, `vs`, `rho`. `vs = 0` is a fluid. `qp`, `qs`: quality factors, where the layer attenuates (see "Attenuation" under "Numerics") |
| `[model]` | `interfaces`: how the layers meet the nodes. `"band-limited"` (default): smoothed to the grid so an interface acts where it lies (see "Accuracy"); `"nodes"`: each node takes the layer it lies in, so an interface acts midway between nodes, up to half a node off |
| `[model.files]` | Or `.npy` arrays for `vp`, `vs`, `rho` (and `qp`, `qs`), relative to the configuration: shape (nz, ny, nx), or (nz, nx) for a section the same at every $y$; `vibe-rations extrude` makes them from a 2D SEG-Y section (see "Marmousi2") |
| `[[model.sphere]]` | Spheres painted over the model (`qp`, `qs` as a layer's) |
| `[attenuation]` | Where the model has a `qp` or a `qs`: `mechanisms` (1 to 5, default 3), the `band` of frequencies $Q$ is held over (Hz; by default the two decades up to the sources' highest frequency) and `reference_frequency`, the one the model's speeds are those of (by default the sources' dominant frequency) |
| `[[source]]` | `position`, `wavelet` (Ricker or Gaussian), and one of `explosion`, `moment`, `double_couple` (strike, dip, rake, m0) or `force` |
| `[receivers]` | `components` (`vx`, `vy`, `vz`, `p`), `[[receivers.line]]`s and `[[receivers.point]]`s |
| `[[snapshot]]` | `field`, `plane` (`xy`, `xz`, `yz` or `volume`), `at`, `interval`, `formats` (`png`, `npy`; a volume is written as `.npy` alone), `clip` (the PNGs' colour limit; by default each snapshot's 99.5th percentile of its magnitudes) |
| `[output]` | `dir`, `record_every` |
| `[inversion]` | For `invert`: `observed` traces, `parameters` (`vp`, `vs`, `rho`; `ip`, `is` or `lambda`, `mu` in place of `vp`, `vs`; and in a model that attenuates `qp`, `qs`), `iterations`, `misfit` (`l2`, `traveltime`, `phase`, `envelope`, `wasserstein`, `awi`), `max_shift`, `filter_order`, `memory`, `initial_step`, `max_step`, `balance`, `fixed_above`, `fixed_below` (hold the model fixed at and below a depth, as layer stripping starts), `fixed_fluids` (hold it wherever the start is fluid, however deep the water), `source_taper` (taper the update to nothing within that many metres of each source, a factor $\sin^2(\pi d / 2r)$ on the preconditioner), `precondition`, `water_level`, `receiver_runs`, `hessian_probes` (precondition by the Gauss–Newton Hessian's diagonal from that many random adjoint runs per shot instead of the illumination), `hessian_smoothing` (its Gaussian smoothing, m), `hessian_balance` (normalise it per parameter), `update_smoothing` (smooth every step by a Gaussian of that σ in metres, as part of L-BFGS's initial inverse Hessian $G P G$, $G$ a Gaussian of $\sigma/\sqrt 2$, so that it stays symmetric), `reconstruct` (rebuild the forward wavefields, as `gradient --reconstruct`; left out, on for an inversion alone on the CPU and off on a GPU or spread over workers; `true` or `false` for every worker), bounds `vp_range`, `vs_range`, `rho_range`, and `qp_range`, `qs_range` as quality factors, the smallest (5 or more) then the largest (`inf` lets a node lose nothing) |
| `[inversion.scale]` | Relative factors on the inverted parameters' steps: `vp`, `vs`, `rho`, `qp`, `qs` (1 by default; only their ratios matter) |
| `[[inversion.stage]]` | Frequency continuation: `max_frequency` (low-pass corner, Hz), `iterations`, `misfit`, `offset_gain` $p$ (each trace times $(\lvert x\rvert / 1\ \text{km})^p$ with the mutes, so that L2 weighs it by the power $2p$ and long offsets count for more) |
| `[[inversion.mute]]` | A mute or one side of a window, in every stage (`[[inversion.stage.mute]]`: one stage's): `keep` (`before` or `after` the line $t = x/$`velocity`$ + $`delay`, $x$ the horizontal offset), `taper` (s), `weight` on the other side (0 by default), `shape` (`cosine`, or `exponential` damping with `taper` its time constant), `shot` (one shot's only, from 0), `spare` ($[a, b]$, signed offsets in m, negative towards $-x$, where it takes nothing), `spare_taper` (m beyond them over which it comes in) and `onsets` (`true`: the line at each trace's own onset plus `delay`, from `onset.npy` beside the observed shot's traces, one a receiver in seconds, instead of $x/$`velocity`; the time damping of frequency-domain FWI from each trace's first arrival) |

The wavelet is the moment rate of a moment-tensor source and the force of a force source. A
Ricker wavelet peaks at 1, so its amplitude is a peak rate; a Gaussian has unit area, so its
amplitude is the final moment. A source with a non-zero final moment leaves a static stress
around it, which dominates pressure snapshots near the source. Velocity has no static part.

**2D runs.** A grid one node across $y$ (`points = [nx, 1, nz]`) is a 2D run in the $x$–$z$
plane, in plane strain: nothing varies along $y$, so a source is a line source along $y$ of
its strength per metre (a `force` in N/m, an `explosion` in N·m/s per metre), positions have
$y = 0$, and there are no absorbing layers across $y$. It is the 3D scheme for fields the
same at every $y$, bit for bit, so gradients, Born runs, Hessian products and inversions work
on it unchanged. P-SV and SH separate: $v_y$, $\sigma_{xy}$ and $\sigma_{yz}$ stay zero
unless a force along $y$ drives them. A 2D trace's tail never ends, so with the
time-dispersion transform (the default) record past the time that matters: the transform
works on the whole record, and cutting it while the tail is still loud spreads error across
the trace (see the research log's "A 2D solver"), or turn it off
(`remove_time_dispersion = false`, stepping at 0.3 of the limit), which also keeps the
snapshots free of time error. The 2D examples do that, and each runs in seconds:
`examples/explosion-2d.toml` (explosion.toml's vertical section, 6.8 k nodes and 927
steps to 0.6 s, when the last waves are in the absorbing layers; first in the web page's list), `examples/layered-2d.toml` (a force under soft sediments
over two crustal layers: surface waves trapped in the sediments, dispersed in the gather)
and `examples/marmousi2-2d.toml` (Marmousi2's central 6 km, below).

## Output

In the output directory:

- `vx.npy`, `vy.npy`, `vz.npy`, `p.npy`: traces, shape (receivers, samples), float32
- `time.npy`: the sample times. Velocities lag stresses by half a step, so the first sample
  is at $\Delta t/2$. By default the traces are free of leapfrog's time error (see
  "Numerics"); snapshots are not.
- `receivers.csv`: the receivers' positions
- `*_gather.png`: one column per receiver, each trace scaled to its own peak
- `run.json`: the run's settings, time step, accuracy figures and warnings, and how fast it
  went: `setup_seconds` (setting it up: the model read, the material, the layers),
  `wall_seconds` (stepping, from the first step to the last, snapshots included, as the
  progress line times it), `cell_updates` (the grid's nodes, `points`, times the steps),
  `forward_runs` (1), `mcells_per_second` (the cell updates of `forward_runs` runs a second
  of `wall_seconds`, in millions: the progress line's last figure, and what the Plan tab's
  machine profiles hold, at the run's `order`), `threads`, `kernels` and `finished`
  (seconds since 1970). A run on the server records its stepping alone, not its pauses, and
  the server lists its speed among its machine's ("Remote runs", "The machine"); the page's
  Plan tab imports it to time runs by (**Import run.json…**, "Web app")
- `snapshots/`: sections as PNG (blue negative, red positive, colour $\propto \sqrt{|u|}$,
  over the model in grey with the absorbing layers darker) or `.npy`

```python
import numpy as np
vz, t = np.load("out/explosion/vz.npy"), np.load("out/explosion/time.npy")
```

`gradient` compares the configured model's traces with observed ones (`<component>.npy` from
an earlier `run`, sampled the same way: give both configurations the same `[time] dt`) by
the L2 misfit, `--balance` weighting each component by its observed energy, and adds:

- `grad_vp.npy`, `grad_vs.npy`, `grad_rho.npy`: $\partial\chi/\partial v_p$, $\partial\chi /
  \partial v_s$ and $\partial\chi/\partial\rho$ at every node, shape (nz, ny, nx) like model
  files; approximate inside the absorbing layers
- `grad_inverse_qp.npy`, `grad_inverse_qs.npy`, where the model attenuates:
  $\partial\chi/\partial(1/Q_p)$ and $\partial\chi/\partial(1/Q_s)$, the speeds at the
  reference frequency and the density held (the derivative with respect to $Q$ itself is
  $-1/Q^2$ times these)
- `gradient.json`: the misfit, the component weights, the checkpoint interval, the most
  memory the run held (with the observed traces: what `memory --gradient` works out
  beforehand), how many receivers sit next to the layers (which makes the gradient
  approximate: move them further in, as many nodes as the stencil reaches, four at order 8),
  and how fast it went, as `run.json` says it (below)

**Speeds of gradients and inversions.** `gradient.json` and `inversion.json` record their
speed as a forward run's, so that it reads as a machine's speed does in the Plan tab: the
work counted in forward runs as the planner counts it (`forward_runs`), a forward run's cell
updates (`cell_updates`), their time (`wall_seconds`), and `mcells_per_second` = `forward_runs`
× `cell_updates` / `wall_seconds`, in millions, at `order`, with `setup_seconds`, `points`,
`threads`, `kernels`, `device` (none on the CPU) and `finished` beside them. A gradient counts
as the middle of the planner's range for it: 4.75 forward runs on a CPU (4.5–5.0), 5.55 on a
GPU (5.0–6.1), times 1.16 rebuilt from the band (`--reconstruct`) or 1.25 inside a surface;
its time is the whole gradient, from the first forward step to the gradient made, a GPU's
opening included (as the planner's figures were measured), not the set-up or the outputs.
An inversion counts its runs as they happen: a forward run for each shot of each line-search
trial and for each of the receivers' runs (`receiver_runs`), a gradient for each shot at
each stage's start and after each step, and for each probe (`hessian_probes`); a trial made
as the gradient run (`invert`, below) counts as the gradient it is; its time is
its runs' own, each run's set-up included, not its pauses on a server nor the observed
traces it makes there. A machine profile at the speed recorded puts the planner's range for
the same run evenly around the time it took: the planner adds a run's and a gradient's
set-up besides, and an inversion timed by inversions' speeds has its runs' set-up in the
speed already, so it adds none then.

The misfit is of the traces as `run` writes them, free of leapfrog's time error by default;
the gradient takes it back through the transform's transpose. Give the observed and the
guessed configurations the same `[scheme]`, with `optimised_for` pinned: optimised
coefficients otherwise follow each model's slowest wave, and the two runs would use
different operators.

```bash
just run truth.toml --out out/observed
just gradient guess.toml out/observed --balance --out out/gradient
```

`invert` runs the configuration's `[inversion]`: each source is a shot, whose observed
traces are in `<observed>/shot-NNN/` as `run --shots` writes them (or `<observed>/` itself for
one source). After every iteration it writes the model, `vp.npy`, `vs.npy` and `rho.npy`
(shape (nz, ny, nx), ready for `[model.files]`; where the model attenuates `qp.npy` and
`qs.npy` too, infinite where a node loses nothing), and `inversion.json`: the settings and each
iteration's misfit, step and largest change, the most memory it has held, and how fast its
runs went so far ("Speeds of gradients and inversions", above). The time step,
the layers' damping and the optimised coefficients' band (`optimised_for`) are held at the
starting model's, so give the observed run the same `[time] dt` (and `pml_vp_max`, and
`optimised_for` too if the observed traces should come from the same operator); `invert`
checks the shapes and, from `time.npy`, the sample times. `observed` is relative to
the configuration's directory, `--out` (and `[output] dir`) to the working directory.

```bash
just run truth.toml --shots --out out/observed
just invert guess.toml --out out/inverted   # guess.toml: [inversion] observed = "out/observed"
```

An iteration is a line search and the gradient where it ends. A trial of the search is a
forward run per shot, and the gradient run at the step taken steps the same forward runs
again. Once L-BFGS has a change of the model and of the gradient to scale its step by, the
step is mostly taken whole (every one of the 30 iterations on Marmousi2's central part), so
the search makes its first trial as the gradient run at once: taken, that is the
iteration's gradient, a forward run per shot saved, about a sixth of an iteration, with the
same misfits, steps and models bit for bit. Shortened, it cost a gradient run where a
forward run would have done, and the searches after it start with a forward run again until
such a step is taken whole. A stage's first step, the gradient scaled to `initial_step`, is
a guess and is tried with a forward run.

The unknowns are each parameter's relative change, $m/m_0 - 1$, at its free nodes. In place
of $v_p$ and $v_s$ they can be the impedances, $I_p = \rho v_p$ and $I_s = \rho v_s$
(`parameters = ["ip", "is", "rho"]`), or the Lamé parameters (`["lambda", "mu", "rho"]`),
with $\rho$ or without it. The model is still $v_p$, $v_s$ and $\rho$, changed at each node
as the parametrisation says, and the gradient and the Hessian's products are taken through
that change of variables, the full products with its second derivatives applied to the
gradient (`src/parametrisation.rs`). The misfit is the same function of the model, but
L-BFGS takes other steps: its first guess at the Hessian is a multiple of the identity in
whichever unknowns it is given. The bounds stay in $v_p$, $v_s$ and $\rho$ (`vp_range`,
`vs_range`, `rho_range`, and $\lambda \ge 0$), and `[inversion.scale]` takes `ip`, `is`,
`lambda` and `mu`. One parametrisation at a time, both of its speeds, and the quality
factors only beside $v_p$, $v_s$ and $\rho$.

The misfit is `l2` by default: half the squared differences, each component weighted by
1/(its observed energy) with `balance`. `traveltime` measures each trace's cross-correlation
time shift (Luo & Schuster 1991), up to `max_shift` seconds; `phase` compares the traces'
phases in a time–frequency (Gabor) transform (Fichtner et al. 2008), regularised where the
synthetic is faint. Both measure every trace alike, whatever its amplitude, except that they
leave out traces quieter than $10^{-4}$ of the loudest of their kind (velocity or pressure),
whose shift or phase would be noise. Three more are meant to be robust against cycle
skipping: `envelope` compares the traces' envelopes (Bozdağ et al. 2011; Wu et al. 2014),
weighted as `l2` weighs the traces; `wasserstein` is the quadratic Wasserstein distance along
time, trace by trace, between the positive and negative parts of each trace made positive and
of unit mass (Engquist & Froese 2014); `awi` finds each trace's Wiener filter from the
synthetic to the observed, of lags up to `max_shift` (a quarter of the record by default),
and measures its energy away from zero lag (Warner & Guasch 2016). Each is an exact
function of the samples, so the gradient stays exact. Frequency continuation (Bunks et al.
1995) runs stages in turn, each low-pass filtering observed and synthetic traces at its
`max_frequency` (a zero-phase Butterworth of `filter_order`, 4 by default) and starting
L-BFGS afresh:

```toml
[inversion]
observed = "out/observed"
misfit = "traveltime"   # stages without their own misfit use this one
max_shift = 0.05

[[inversion.stage]]
max_frequency = 5.0
iterations = 5

[[inversion.stage]]
max_frequency = 10.0
misfit = "l2"
iterations = 5
```

Mutes weigh the traces by time and offset, observed and synthetic alike, before the filter:
each keeps one side of a line $t = x / v + t_0$ ($x$ the receiver's horizontal distance from
the shot), multiplies the other by `weight` (0 removes it),
and goes from one to the other with a half cosine over `taper` seconds, starting at the line,
or with `shape = "exponential"` as $e^{-\tau/\text{taper}}$, $\tau$ the time past the line: the
time damping that frequency-domain FWI applies from the first arrivals (Brossier et al.
2009).
The misfit becomes $\chi(F M s, F M d)$ and its adjoint source $M F\, \partial\chi$: still
exact, since the weights are fixed. Muting before filtering keeps a removed arrival from being
smeared back across the line by the filter. Times count from the run's start, so `delay`
includes the wavelet's own (1.2/$f_0$ for a Ricker); the taper should be at least half the
dominant period. One mute can leave out slow surface waves; two make a
window, e.g. around the P arrivals for the time shifts:

```toml
[[inversion.mute]]   # what comes before the P waves
keep = "after"
velocity = 3000.0
delay = -0.1
taper = 0.1

[[inversion.mute]]   # what comes after them, down to a hundredth
keep = "before"
velocity = 2000.0
delay = 0.3
taper = 0.2
weight = 0.01   # far below the P waves' amplitude over the later waves', or those win the correlation
```


## Memory

`just plan <config>` (`vibe-rations plan`) plans a run without building it, so a model of
any size gets an answer at once: what `check` would print (the grid, the time step against
its limit, points per wavelength against the fewest its order wants, the warnings), then
the memory of each way to run it, marked where it is more than this machine has, and what
it writes:

```
memory     170 MiB  run
          4.56 GiB  gradient
          2.44 GiB  gradient --reconstruct
                 –  gradient --surface: refused, the surface 4 nodes in from the layers leaves no room inside along y
           215 MiB  run --gpu: on the GPU, at most
          2.16 GiB  gradient --gpu: on the GPU, at most
            15 GiB  available now
disk      8.61 MiB  run writes, at most: traces 3.11 MiB, gathers 2.34 MiB, snapshots 3.16 MiB, run.json 1.96 KiB
```

That is `examples/marmousi2-central.toml`. With several sources it adds `run --shots` (one
shot at a time), and with an `[inversion]` both ways of inverting. What a run would refuse
has no figure but says why, as above: a surface with no room inside the layers (every 2D grid,
and Marmousi2's thin slices), or an `[inversion]` that `invert` refuses (the run itself takes
no notice of it). On the GPU the run holds
its wavefield, material and layers there, and up to 64 MiB of the receivers' readings before
it fetches them; a gradient there adds the adjoint run, the strains it correlates and the
checkpoints' few segments it replays (rebuilt from the band, `gradient --gpu --reconstruct`,
one copy of the velocities and the band's positions instead), and `invert --gpu` holds one shot's gradient at a time
(`invert --gpu: on the GPU, a shot at a time`). Those are counted byte for byte against the
GPU's kernels run on the CPU; what a card's driver adds on top can't be tested without one. The traces' and `.npy` snapshots' sizes are exact; PNGs are counted
uncompressed, which they seldom come near. `--json` prints it all for programs
(`memory::Preview`): the web page's plan and the server's `POST /api/plan` give the same.
`check` is unchanged: it sets the run up, and so refuses one larger than the machine.

`just memory <config>` (`vibe-rations memory`) itemises one of them, part by part:

```
      14 GiB  wavefield: 9 arrays on the padded grid
      12 GiB  material: 8 arrays on the padded grid
    4.49 GiB  model: vp, vs and rho
     955 MiB  absorbing layers' memory
      13 KiB  sources' pre-warped time series
    1.79 MiB  traces
      32 GiB  held throughout the run
      32 GiB  at most, plus a few MiB
    7.13 GiB  available now
```

That is `examples/layered.toml` on a $1001 \times 1001 \times 401$ grid. Per node of the grid
padded by the stencil's half-length, the wavefield and material take 68 bytes; the model 12
bytes per interior node; the absorbing layers 24 bytes per layer node; the traces 4 bytes per
sample per receiver and component; with the time error removed, each source 8 bytes per time
step; and a volume snapshot needs 32 bytes per node more while it is written. The time step,
which sets the number of steps and samples, comes from the model's extremes, read from its
layers and spheres, or from its `.npy` files a piece at a time. A test checks that the count
matches what a run allocates, byte for byte.

A gradient run holds much more, and `just memory <config> --gradient` counts it: besides the
forward run, a second solver for the adjoint, the observed traces and the residuals,
$\lceil N/k \rceil$ checkpoints of the wavefield and the layers' memory (36 bytes per padded
node each), $k + 1$ copies of the velocities for the segment being replayed (12 bytes per node
each), the correlation sums and the two strains (112 bytes per node), and the illumination
(8 bytes per interior node). The default interval $k = \lceil\sqrt{3N}\rceil$ about
minimises the checkpoints and the segment together, at about $24\sqrt{3N} \approx 42\sqrt N$
bytes per node, so for
`examples/layered.toml` (1,611 steps) a gradient takes 3.64 GiB against the forward run's
147 MiB, and on the grid above 798 GiB. Rebuilding the forward field backwards instead of
storing it (the roadmap's step 3) is what would cut that. A second test checks this count
against a real gradient run.

`just memory <config> --invert` counts an inversion: one shot's gradient run at a time, every
shot's observed traces, three models (as it stands, the start, and the one a step is tried
at), the gradient and illumination summed over the shots, and per unknown the L-BFGS pairs
($16m$ bytes for memory $m$), four more numbers (the unknown, its gradient, the
preconditioner and the node's index) and what a line search holds while its first trial is
a gradient run (its direction, the trial, and whether a bound holds the unknown: 17 bytes);
with a stage that mutes or filters, a muted and
filtered copy of the observed traces too, and the misfits' weights, offsets and phase kernels.
Unknowns are counted at every free node, so a
model with fluids (no $v_s$ unknown there) needs a little less. A third test checks it against
a real inversion.

`run`, `check`, `gradient` and `invert` refuse a run that needs more than the machine has available
(Linux's `MemAvailable`, or a container's memory limit) before allocating anything. The web
app shows the estimate under the configuration as it is edited, against the limit it refuses
runs above: the 4 GiB a browser gives WebAssembly, less 128 MiB for the program. It writes no
snapshots, so a volume snapshot costs it nothing. The server below has no such limit.

## Speed

The solver is limited by memory bandwidth, and in a build for baseline x86-64 by its
arithmetic too, so the update loops are arranged to read as little from memory as they can,
and compiled to do their arithmetic as widely as the CPU allows, without changing a single
bit of the results:

- **Bands of rows, marching up.** Each update splits the interior into bands of four whole
  rows, and each task works through its band's column plane by plane upwards. The
  $z$-derivatives read $2L$ planes of three fields for every plane they update, $L$ the
  stencil's half-length; marching upwards, all but one of those were read a plane earlier and
  are still in the cache. Updated a whole plane at a time, as before, a large grid's planes
  had left it by then.
- **AVX2 where the CPU has it.** On x86-64 the update loops are compiled twice, for the
  build's target (SSE2 for the default build, so it runs on any x86-64 CPU) and with AVX2,
  and the run picks the AVX2 copy when the CPU has it. Without FMA, and since Rust never fuses
  $a b + c$, both do the same operations in the same order, eight values at a time instead of
  four, so the results are identical bit for bit; tests run both and compare every value.
  `VIBE_RATIONS_SIMD=off` runs the plain copy, for comparisons, or where AVX2 misbehaves (in
  a virtual machine, say). The set-up summary and `run.json` say which ran (`kernels avx2`,
  or `kernels plain` with the reason). Apple silicon and the browser have only the plain
  copy, compiled with NEON and SIMD128. A build for the host's CPU (`RUSTFLAGS="-C
  target-cpu=native"`) compiles the plain copy with its features too, so to run without AVX2
  use the default build with the variable.
- **A row's derivative in one pass.** A derivative along a row adds the stencil's $L$ pairs
  of values, nearest pair first. The loop that does it is compiled for each $L$ and keeps a
  value's sum in a register until every term is in, where it used to pass over the row once
  a term, reading and writing the sum each time: the same operations on each value in the
  same order, so the same bits, which a test holds at orders 2 to 16. On four cloud cores a
  step takes 4 to 5% less time for it at order 8, 2% less at order 4 and 10 to 12% less at
  orders 12 and 16, on one thread and on four alike (the research log's "A row's derivative
  in one pass" and "The one pass at eight terms").
- **Fused multiply-adds, if asked for.** `run --fma` steps with a third copy of the loops, in
  which a product and the sum it feeds are rounded once instead of twice
  (`VIBE_RATIONS_SIMD=fma` does the same for every command). It needs AVX2 and FMA on x86-64
  and is always there on Apple silicon. On gauss it is 2–3% faster, and the traces then
  differ from the default's in their last bits, by up to $2 \times 10^{-5}$ of the peak after
  `examples/layered.toml`'s 1,666 steps. It is off by default, since the default's results
  are the same bits from every copy of the loops and from a GPU.
- **Subnormal numbers flushed, if asked for.** Ahead of every first arrival the stencils'
  precursors climb from nothing through the numbers below $1.2 \times 10^{-38}$, too small
  for full precision, and an Intel CPU takes each operation on one through microcode: 100 to
  170 times slower on a cloud machine's Xeon. In `examples/layered.toml` up to 4.4% of all
  values are subnormal at once, every one of them within the first 216 of its 1,666 steps.
  `vibe-rations --flush-subnormals <command>` has an x86-64 CPU read such a number as zero
  and write zero where it would make one (under Linux, which starts every thread of the
  program with the flags that do it; refused elsewhere). On that machine's four cores
  `examples/explosion.toml`'s run of 534 steps then takes a fifth less time (21% by the
  median of fifteen pairs of runs made in turn, 9 to 33%), the layered example's a tenth
  less, and its gradient 14 to 17% less. The traces differ from the default's by up to
  $3 \times 10^{-5}$ of the peak after the layered example's steps, and a run's `run.json`,
  `gradient.json` or `inversion.json` says `"subnormals": "flushed"`. It is off by default:
  the default's results are the same bits from every copy of the loops and from a GPU, which
  keeps subnormal numbers at no cost, and Rust's compiler takes the flags this sets as never
  set (the research log's "Subnormal numbers ahead of the first arrivals"). It is refused
  with `--gpu`, with `--remote` (start the server with it instead: its runs then flush) and
  with workers, whose shots must come out the same bits wherever each runs.
- **A gradient step's correlations in one pass** over the sums they add to, and the adjoint
  strain rate added in place.

On gauss (a 6-core Xeon E5-1650 v3 with AVX2; `deploy/simulation-host/`), order 8, the
default build as the published image runs it, before and after (the research log's
2026-11-25 entry):

| Run | Nodes × steps | Before | After |
|---|---|---|---|
| `examples/layered.toml`, 12 threads | 1.35 M × 1,666 | 91 Mcell/s | 111 Mcell/s |
| the same, 6 threads | | 74 Mcell/s | 106 Mcell/s |
| Marmousi2's central part forward (`central-true.toml`) | 1.39 M × 1,750 | 102 Mcell/s | 117 Mcell/s |
| the whole section's grid (`whole-true.toml`), 300 steps | 19.3 M × 300 | 85 Mcell/s | 114 Mcell/s |
| the central part's gradient, checkpoints | 1.39 M × 1,750 | 119 s | 102 s |

A build for the CPU (`-C target-cpu=native`) is now within 1–3% of the default one. The plain
loops alone run at 99, 100 and 85 Mcell/s on the three forward runs.

On an M1 Max (8 performance and 2 efficiency cores, 10 threads), natively (`just in mac`),
which gets the bands and the correlation pass but has no AVX2 copy, the same runs, two each,
with desktop apps running alongside (the research log's 2026-11-26 entry):

| Run | Before | After |
|---|---|---|
| `examples/layered.toml` | 211 Mcell/s | 229 Mcell/s |
| Marmousi2's central part forward | 237 Mcell/s | 198 Mcell/s |
| the whole section's grid, 300 steps | 282 Mcell/s | 318 Mcell/s |
| the central part's gradient, checkpoints | 51 s | 62 s |

The bands pay on large grids there too, but the central part, whose planes stay in cache and
whose 41 rows make only 11 bands for 10 unequal cores, lost 16%, and its gradient 20%.

### On a GPU

`vibe-rations run <config> --gpu` takes every step on the machine's GPU instead: the
updates, the absorbing layers, the free surface, the sources and the receivers. Each thread
there updates one node with the solver's own operations in the solver's order, compiled
without fused multiply-adds, so the results are the CPU's bit for bit: every trace, gather
and snapshot is the same file, and `run.json` gains a `device` line. The CPU stays the
reference; tests step the same kernels against the solver and compare every value, on a GPU
where there is one and, since their source also compiles as C, on the CPU everywhere else.

It reaches the card one of two ways, and `--gpu` alone takes the first that is there:

- **CUDA** (`--gpu=cuda`), for an NVIDIA card: CUDA's run-time compiler (`libnvrtc`) compiles
  the kernels as a run starts, and the driver (`libcuda`) runs them.
- **OpenCL** (`--gpu=opencl`), for any card whose driver brings OpenCL, an NVIDIA card's
  among them (which then needs nothing of CUDA's): the driver compiles the kernels itself.
  `VIBE_RATIONS_OPENCL_DEVICE` picks a device by a part of its name where the first GPU isn't
  the one wanted.

Both compile the one source held in the binary (`src/cuda/kernels.cu`, written in what C,
CUDA C and OpenCL C share), told not to fuse products into sums, so both give the CPU's
bits. Nothing more is needed to build it: the libraries are looked for on the machine when a
run asks, and where one is missing `--gpu` says which.

A model that attenuates steps there as well, the mechanisms' memory on the card with the
fields, bit for bit like the rest: on two GTX 1080s LOH.3 writes the CPU's files through
CUDA and through OpenCL, at 1.6–1.7 times the time of the elastic LOH.1 on the same grid.
Its gradients, inversions, Born run and Hessian go through the kernels too (below), with
what the adjoint run's relaxations keep on the device beside the fields, and they are the
CPU's bit for bit as well: both cards pass the library's tests of them by either route, and
the tutorial's gradient with $Q_p = 80$ and $Q_s = 40$ comes out as the CPU's files, its
gradient for $1/Q_p$ and $1/Q_s$ among them, in 1.7–1.9 times the elastic gradient's time
on the card and 1.45–1.46 times on the CPU (two evenings' runs).

`gradient --gpu` and `invert --gpu` take the gradient there too, by either route
(`--gpu=cuda`, `--gpu=opencl`): the forward run, keeping its checkpoints on the host, the
adjoint run, the replay and the correlations, so an inversion's misfits, gradients and models
are the CPU's bit for bit. They replay checkpoints, or rebuild the forward wavefield from the
band as the CPU does (`gradient --gpu --reconstruct`, or `reconstruct = true` written in
`[inversion]`), the CPU's rebuilt gradient bit for bit, keeping one copy of the velocities on
the card where a replay keeps a segment's: whole Marmousi2 in 3D at 25 m needs 5.8 GiB there
against 23.2, and its gradient took 5 min 20 s on a GTX 1080, which can't hold the replay; on
Marmousi2's central part the rebuild takes 1.22 times the replay's time. `--surface` and the receivers' runs of `[inversion]` stay on the CPU. The Hessian goes there too, bit for bit:
an inversion's Gauss–Newton diagonal (`hessian_probes`) and its products, and in the library
the Born run, the Hessian's products and its entries between nodes (`cuda::born`,
`cuda::hessian_product`, `cuda::hessian_block`; `VIBE_RATIONS_HESSIAN_GPU=cuda just
hessian-matrix <name>` runs the poster study's blocks on the card). The poster's 3D block, 303
columns on 133 × 37 × 133 nodes, takes 227 s on a GTX 1080 against 1751 s on all twelve
threads of the six-core Xeon beside it. The correlations are summed in
double precision, as the CPU sums them, so through OpenCL a gradient needs a device that has
it; one without steps forward runs only, and says so.

On gauss's GeForce GTX 1080 (from 2016, 8 GiB), the runs above, beside gauss's CPU timed
the same night on the idle machine and the M1 Max's figures above (the research log's "The
time step on a GPU"):

| Run | GTX 1080 | gauss's CPU | M1 Max |
|---|---|---|---|
| `examples/layered.toml` | 446 Mcell/s | 108 Mcell/s | 229 Mcell/s |
| Marmousi2's central part forward | 504 Mcell/s | 114 Mcell/s | 198 Mcell/s |
| the whole section's grid, 300 steps | 664 Mcell/s | 114 Mcell/s | 318 Mcell/s |

The whole section's 19.3 M nodes take 1.6 of the card's 8 GiB. `VIBE_RATIONS_CUDA_BLOCK` sets
the threads of a block along $x$, $y$ and $z$ (`32,4,4`, the fastest of thirteen shapes
there); `--fma` with `--gpu` lets the compiler fuse products into sums
(`VIBE_RATIONS_SIMD=fma` asks the same of `gradient --gpu` and `invert --gpu`), which is 2%
slower there and no longer the CPU's bits. `VIBE_RATIONS_NVRTC` names CUDA's compiler's library, and
`VIBE_RATIONS_OPENCL` OpenCL's, where the loader doesn't find them.

Through OpenCL the same card steps at the same speed (475, 497 and 651 Mcell/s for the three
runs above) and writes the same files, but NVIDIA's driver keeps one CPU core busy while it
waits, which CUDA doesn't. A gradient of Marmousi2's central part takes 30 s by either route
against the CPU's 104 s, the same files from all three.

On an M1 Max, through Apple's OpenCL, `examples/layered.toml` steps at 682–700 Mcell/s
against the CPU's 217–221. The results are not the CPU's bits there: the traces differ by
$2 \times 10^{-5}$ of their peak, and we have not found why. The GPU has no double
precision either, so it steps forward runs and makes no gradients. A device tests its
arithmetic when it opens, and `run.json`'s `device` says whether it is the CPU's.
`VIBE_RATIONS_OPENCL_OPTIONS` adds to the OpenCL compiler's options. No AMD or Intel card has
run it yet (the research log's "The GPU's kernels through OpenCL").

### Over several workers and machines

An inversion's shots are independent until their gradients are summed, so `invert` can hand
them to several workers at once. `--cpu` with `--gpu` adds the machine's CPU beside its card,
and each `--worker <command>` adds a process that the command starts, most often on another
machine:

```sh
vibe-rations invert central.toml --gpu --cpu \
    --worker "ssh noether vibe-rations worker --gpu"
```

`vibe-rations worker [--gpu]` takes shots from its standard input and answers on its standard
output; the other machine needs only the same build, since the configuration and the model
travel with the jobs. Each worker takes the next shot when it is free, unless the shots left would
finish sooner without it, and the results are added in shot order, so the models, misfits and
history are those of one worker, bit for bit. Every machine computes the set-up's
transcendental functions with the same pure-Rust library (`src/maths.rs`), so their bits
agree. The output lists which worker took each shot and how long it took.

On Marmousi2's central part (5 shots, 3 iterations; the research log's "Shots spread over
workers and machines"):

| Workers | Wall time | Faster |
|---|---|---|
| gauss's GTX 1080 | 10:23 | 1 |
| + gauss's CPU (`--cpu`) | 8:11 | 1.27 |
| + noether's GTX 1080 (`--worker`, over ssh) | 6:04 | 1.71 |

The Hessian's products and probes stay on the inversion's own worker.

## Remote runs

A machine with more cores and memory can do the computing for both the command line and the
web page. It runs `vibe-rations serve`, which keeps runs going whether or not anyone is
connected, so a long run survives a dropped connection and can be picked up again. The server
listens on that machine's localhost only, and SSH, with your keys and `~/.ssh/config`, does
the authentication and encryption.

On the remote machine, which needs Docker or Podman (`ENGINE=podman`), from your machine:

```bash
just remote-up me@bigbox
```

That starts the image `ghcr.io/vehagn/vibe-rations` there, with the runs and their results
in a volume, or where the machine's `/etc/vibe-rations.conf` puts them (`data=/srv/data/runs`).
`deploy/simulation-host/setup.sh` sets a Debian machine up for all of it (Docker, the server,
a clone with its dev container for the studies), and its README records the machine it was
written for, gauss. `just remote-update me@bigbox` replaces it with the latest image (runs in
progress are lost; results are kept). Without `just`, it is one `docker run`:

```bash
ssh me@bigbox docker run -d --name vibe-rations --restart unless-stopped -p 127.0.0.1:8088:8088 -v vibe-rations:/data ghcr.io/vehagn/vibe-rations:main
```

**Command line.** `--remote` sends the configuration (and any `.npy` model files) over an SSH
tunnel the CLI opens itself, follows the run, and writes its results locally as a local run
would:

```bash
vibe-rations run examples/layered.toml --remote me@bigbox
vibe-rations remote me@bigbox list
vibe-rations remote me@bigbox info       # its machine, GPUs and recent speeds
vibe-rations remote me@bigbox attach layered-1795184607-3f2a
vibe-rations remote me@bigbox cancel layered-1795184607-3f2a
```

If the CLI stops, the run carries on; `attach` follows it again and fetches its results.
Progress is one line, rewritten in place (a line a minute when not on a terminal): share
done, step, speed and time left. To fire a run off and come back later:

```bash
vibe-rations run big.toml --remote me@bigbox --detach      # prints the run's id
vibe-rations remote me@bigbox list                          # the ids, progress and time left
vibe-rations remote me@bigbox fetch big-1795190000-1a2b     # its results, once done
```

`attach` and `fetch` write into `out/<the run's id>` unless given `--out`.

The destination can be anything `ssh` accepts, or a URL (`--remote http://localhost:8089`)
for a tunnel opened another way. In the dev container, which has no SSH keys, open the tunnel on the
host (`just tunnel me@bigbox`) and use `--remote http://host.docker.internal:8089` (the solver
image's server answers that name; one started otherwise needs `--allow-host
host.docker.internal`).

**Web page.** The server also serves the page:

```bash
just tunnel me@bigbox     # ssh -N -L 8089:127.0.0.1:8088 me@bigbox
```

and open http://localhost:8089. The page knows a run server served it from `mode.json`,
which the server answers itself (`{"server": true}`, never kept), whatever its page's files
hold; a static host serves the `{"server": false}` the page's build writes, and the page asks
it nothing more. The page and the server are built together (the solver's image), so they
agree. It is the hosted page, built the same way, with the same examples, Marmousi2's
included: the image's build fetches Marmousi2 (467 MB, which a build cache keeps) and makes
their model files as the page's image does, and fails if it can't. **Compute** chooses
between the server and this browser;
**Runs** lists the server's runs to attach to, including ones started from the command line,
each in a few words: its name, "FWI" for an inversion, and where it is ("not started",
"running, 40%", "paused, 40%", "done", "failed", "interrupted" by a restart, or still "not
started" if a restart interrupted it before it started, as it has no results), with "results
only" for a run done or failed whose wavefield the server no longer holds (after a restart,
or once it made room for another run);
a name too long for the list is cut short. The list shows the run the page is on. Attached to
a finished run, the page shows its numbers, its pictures while the server still holds them,
and its output files to download (the traces too); **Delete this run…** deletes it from the
server, results and all, once you confirm. With the server chosen, the FWI tab's inversions run there too, each a run of its own that
outlasts the page; attaching to one brings back its start, true model, misfits and pictures,
and `vibe-rations remote … attach|fetch` fetch its model and `inversion.json` like `invert`'s.
Choosing a configuration (an example, Apply, an opened file) sets nothing up on the server:
the page plans it with its own WebAssembly and shows it as the server would before the first
step (the model under the section, the run's numbers, its empty traces), and the first
**Run** makes the run there, named after the Plan tab's file ("Setting up", and, once
sending its model files has taken a second, which one is on its way). A run the server
can't start now, short of memory or refused as it is set up, is said
in words ("The run didn't start: …"), leaves nothing there, and Run can be pressed again;
Pause pressed before the start is sent calls Run off. Only a configuration the page can't
plan though it may run (model files too large for its WebAssembly, or layers no rock could
be under spheres that may cover them, which only setting it up can judge) is set up on the
server, paused, to show it, the info list saying why. A run started from the page keeps
going when the page is closed, and so does one started and then paused; a run set up to
show a configuration, never started, goes with the page: closing it, or setting another
configuration up, has the server forget that run (and only if nobody has started it); a page
the browser brings back (its back-forward cache) sets it up again, and so does Run once the
server has forgotten it after an hour without a word about it, or once a restart of the
server has interrupted it (it is then forgotten), which then runs it. Run does the same on
another page's run that a restart interrupted before it started, attached from the list,
leaving that run to its page. When
the connection drops, the page says "Reconnecting…" and picks the run up again once the
server answers; a request the server hasn't begun to answer in 20 s counts as a dropped
connection (Run's start too, which the server answers once it has set the run up: a longer
set-up reads "Reconnecting…" until it is done). The memory line shows what the run needs there, planned on the
page (model files included), against what the server has available. Turning **Live pictures** off leaves progress only: the page asks
for the run's status every 2 s instead of a section and a gather five times a second, which
matters over a slow link; in the browser, the solver stops drawing. A page in a tab that
can't be seen does the same until it is shown again.

**Plans.** `POST /api/plan` answers as `vibe-rations plan --json` does, setting nothing up,
so it plans runs larger than the server: send the TOML as the body (`curl --data-binary
@run.toml localhost:8089/api/plan`), or a form with the TOML in a part named `config` and
each model file in a part named as the TOML names it (`curl -F config=@run.toml -F
'm/vp.npy=@m/vp.npy' -F 'm/vs.npy=@m/vs.npy' -F 'm/rho.npy=@m/rho.npy' …`). It never reads
the server's own files. It holds what it is sent in memory while it plans, up to 1 GiB;
more gets a 413, which curl gets before it has sent anything. Plan a larger model where its
files are, with `vibe-rations plan`.

**Headless runs.** The server counts a run as watched while someone asks for its pictures,
and as headless once nobody has for 5 s: runs from the command line, and from the page with
live pictures off or closed. A headless run draws no pictures and steps in chunks of about
2 s instead of 0.1 s (while no watched run shares the machine). On a 4-core machine a
4.9-million-node run took 18.7–19.6 s headless and 21.3–22.1 s watched with pictures five
times a second: about 12% less time, and next to nothing over the network.

**Runs nobody asks about** are forgotten, which is deleting them, counted from the last
request about each (its status, pictures, files, a pause…; the list of runs doesn't count):
a run never started (created, or set up paused and never resumed, as the page sets one up
to show a configuration it can't plan) after an hour, and a run started and then paused
after a day. A running run is
never forgotten, and a finished one (done or failed) is kept until deleted, so a long run
outlasts the page or the command line that started it. `vibe-rations serve
--forget-unstarted SECONDS --forget-paused SECONDS` sets the two times. They are counted on
the server's monotonic clock, so a step of the system clock (NTP correcting it, a virtual
machine restored) forgets nothing. The time a run was last asked about is kept with it, so
a restart doesn't start it again (one in the future counts as just now); a run the restart
interrupts is forgotten as a run never started if it never was, and kept as a failed run is
if it was. Each run's status says whether it `started` and when it was last asked about
(`seen`, in seconds since 1970). A client that set a run up and leaves without starting it
can forget it at once: `POST /api/runs/ID/forget` deletes a run never started, as `DELETE`
does, and answers 409 for a started one, which it keeps. The page sends it as it goes
(`pagehide`, with fetch's `keepalive`) for a run it made and never started: one its Run made
whose start isn't sent yet, or one set up to show a configuration.

**The machine.** `GET /api/info` describes the server's machine, for planning runs for it:
besides the version, the solver's threads and the memory available to a run, `machine` has
its CPU as the system names it (`/proc/cpuinfo`'s model name, or on ARM the board's or the
CPU's implementer and part; macOS's `machdep.cpu.brand_string`), its physical cores where
the system says, its logical threads, its memory in all (`MemTotal`, `hw.memsize`) and the
update loops a run steps with (`kernels`: `avx2`, `plain` or `fma`). `gpus` lists its GPUs,
each with its driver (`kind`: `cuda` or `opencl`, a card both offer listed under each), name,
memory, memory free where the driver tells it (CUDA's, with when it was asked, `checked`)
and whether it computes in double precision (`doubles`), which a gradient on a GPU needs.
The drivers are asked once, in the background as the server starts, since loading one can
take seconds, each in a process of its own (`vibe-rations gpus`, hidden), so that a broken
driver that crashes ends that process and not the server, and one that hangs keeps the
other from being asked no more: until they have answered, `gpu_search.finished` is false, and then
`gpu_search` says what each found (`gpus`, `no_driver`, `no_gpu`, or `failed`, the server's
log saying why). CUDA's free memory is asked again, in the background, when a request finds
it more than a minute old: asking takes a context on each card, too much for every request,
and a context held would keep its memory from runs. `speeds` lists how fast the runs it
finished went, newest first, at most five of each kind (`run` or `inversion`) on each
device (`cpu`, or a GPU as `cuda: NAME`), of 2D runs and of 3D ones: each with what its `run.json` or
`inversion.json` recorded (`mcells_per_second`, a forward run's Mcell/s as the Plan tab's
machine profiles hold it, with `wall_seconds`, `forward_runs` and `cell_updates`, of which it
is made), its `order`, `points`, `threads`, `kernels` and when it `finished`. They are kept
in the data directory (`speeds.json`), so they outlast a restart and the runs, deleted or
not; a server that lost the file finds them again in its finished runs' outputs. `vibe-rations
remote me@bigbox info` says all of it in words. Nothing in the answer names the machine,
anyone on it, or a path.

**Other sites' pages.** A page open in your browser can send requests to the server through
your tunnel too: a POST of plain text, say, which the browser sends anywhere without asking
the server first (the Fetch standard's "simple" requests), so that the page can create, start
or forget runs without seeing the answer (cross-site request forgery; Barth, Jackson and
Mitchell 2008); or, from a name of its own that its owner then points at 127.0.0.1, read every
answer, results and model files included, which the browser takes for the page's own (DNS
rebinding; Jackson et al. 2009). So the server answers only requests addressed to a name it is
reached by, as the browser writes it in the request's Host header (RFC 9110): `localhost` and
names under it, loopback addresses (`127.0.0.1`, `[::1]`) and the address it listens on, at
any port; another name gets a 403, and a Host that isn't one, or two of them, a 400 (RFC 9112). And it takes a
request that changes something (any but GET and HEAD) only from its own page or from a program:
one whose Origin header, which browsers send with every such request, names another page, or
`null` (as a page over https or without a referrer sends), gets a 403. The command line, curl
and the page served by the server itself are answered as before. A name to reach it by besides
those is given with `vibe-rations serve --allow-host NAME` (once for each), and is only as
safe as the DNS that answers for it: the solver image gives `host.docker.internal`, the dev
container's way to a tunnel on its host. Not a proxy serving the page over https: the changes
its page asks for carry an https Origin, which is not the server's own, and are refused. This keeps other pages out, not people: it is no authentication, and anything
else that can open a connection to the port can do anything there, so the server still listens
on localhost only, behind SSH.

**The API** is plain HTTP and JSON (listed in `src/server.rs`): create a run from a
configuration (with a key of the client's, `?key=`, a request sent again after its answer
was lost is answered the run it made rather than making another), upload its model files (each with its length, `Content-Length`: one sent in
chunks is refused, since a part cut short would read as the whole), start, pause, resume,
forget or delete it (pausing a
paused run, or resuming a running one, answers its status and changes nothing), read its
status, draw sections and gathers as PNG (in a colour map, `?map=classic`, `dark` or `grey`)
or send their values as raw little-endian 32-bit floats for a client to colour (`?format=f32`, the
shape in `X-Width` and `X-Height` or `X-Receivers`, `X-Samples` and `X-Recorded`; a gather's
from sample `from` on, so a client following the run fetches only what is new; the model
under a section from `/underlay`), and fetch its traces and outputs. An inversion is a run
with `kind=inversion` and a `truth.toml`; it steps a unit of work at a time (a shot of
observed traces, the start, an iteration), pauses between units, and draws its model,
update and gradient as PNG. Each run keeps its
configuration, model files, status and outputs in a directory of its own under the server's
`--data`; after a restart, finished runs' results are still there, and runs that were in
progress are marked interrupted, at about the step they had reached (a running run's is
saved every 5 s). A status written by a server from before runs were
forgotten reads as started if the run finished, was running, or took a step, and as last
asked about when the new server loads it, so an upgrade forgets nothing at once.

## Marmousi2

Marmousi2 (Martin, Wiley & Marfurt 2006), the elastic successor of Marmousi (Versteeg 1994),
is a 17 km section of a faulted margin under 450 m of water, 3.5 km deep, sampled every
1.25 m. `just marmousi2` downloads it (three SEG-Y files, 467 MB, checked against their
SHA-256 sums) into `data/marmousi2/` and makes model files from it with `vibe-rations
extrude`, a few hundred kilobytes each, in `examples/marmousi2/` (both git-ignored):

```bash
just in marmousi2                                 # once
just in run examples/marmousi2/marmousi2.toml     # about a minute
```

Three of them run in the web page too, and both images' pages have them (the hosted page's
and the solver's, whose builds fetch and convert Marmousi2 themselves):
`examples/marmousi2-50m.toml`, the whole section decimated to 50 m (1 M nodes, 15 s on ten
threads of an M1 Max), `examples/marmousi2-central.toml`, its central 6 km at 25 m (21 s),
and `examples/marmousi2-2d.toml`, the same part in 2D (34 k nodes, a few seconds on the
command line, about 12 s on the web page, which draws it as it goes).

`extrude` reads a 2D section as SEG-Y (IBM or IEEE floats) or as Seismic Unix files (`.su`,
SEG-Y's traces without its file headers, as GO_3D_OBS's), averages it over each node's
cell (density arithmetically, $\rho v_p^2$ and $\rho v_s^2$ harmonically, the long-wave
averages across fine layers of Backus 1962; a node is fluid when most of its cell is, and a
solid node whose water would leave $v_p$ under $\sqrt{4/3}\,v_s$, as at a hard seabed, takes
its rock's averages alone), with `--qp` and `--qs` the quality factors too ($1/Q$ averaged
with the compliances as weights, as the solver averages it at an interface),
optionally smooths the solid part for a starting model (its speeds, or with `--slowness` its
slownesses, which keeps a thin slow layer slow), optionally caps Poisson's ratio first
(`--max-poisson 0.25`, as the published elastic inversions of Marmousi2 did), and writes
sections, (nz, nx), which a run repeats along $y$: a 2.5D model through which the waves spread in 3D. `examples/marmousi2/` has the whole section
at 25 m (`marmousi2.toml`: an air gun in the water, ocean-bottom nodes along the seafloor)
and its central 6 km for gradients and inversion (`central-true.toml`, the model as it is,
and `central.toml`, the start: $v_p$ and $v_s$ smoothed over 250 m). The sediments under
the seafloor have S waves as slow as 303 m/s, so at 25 m the grid carries 3 Hz: a Ricker
wavelet at 1.2 Hz.

`just in marmousi2-bench` times them on the dev container's four cores (Apple M1 Max, Colima,
8 GiB; two runs):

| Run | Nodes × steps | Wall | Speed | Peak memory (planned) |
|---|---|---|---|---|
| Forward, whole section, order 8 | 3.94 M × 3,034 | 68–69 s | 178–181 Mcell/s | 425 MiB (471) |
| Forward, whole section, order 4 | 3.94 M × 2,694 | 41–43 s | 258–271 Mcell/s | 420 MiB (433) |
| Gradient, central part, order 8 | 1.39 M × 1,750 | 68–71 s | 4.5–4.6 forward runs | 4.29 GiB (4.27) |
| Gradient, central part, order 4 | 1.39 M × 1,750 | 52–53 s | 4.3–4.4 forward runs | 3.90 GiB (3.86) |

The peak is the resident memory measured, the plan `vibe-rations memory`'s. Order 4 runs
faster on the same grid, but at 4 points per wavelength it is outside its range; for order 8's
accuracy it would take about four times as long. A gradient holds 26 times the forward run's
memory, so one of the whole section (15 GiB) doesn't fit the container, and the gradient runs
use the central part. Five iterations of `invert` from the smoothed start (40 minutes, 2.4 GiB; 4.4 with checkpoints)
bring the misfit to 58% of the start's, but not the model nearer the truth. The slow waves
along the seafloor (about 300 m/s, mispredicted by a cycle or more) are why: four fifths of the
misfit is within 1 km of the sources and more than half arrives after a 400 m/s line, and below
750 m that part of the gradient turns $v_s$ away from the truth. `just marmousi2-study <name>`
(`studies/marmousi2_study.rs`) measures that split and compares the tools on main from the same
start, five iterations each:

| | L2 left | $v_p$, 500–750 / 750–1000 / 1000–1500 m | $v_s$, the same |
|---|---|---|---|
| L2 | 57.9% | 0.900 / 0.994 / 1.020 | 0.973 / 1.095 / 1.070 |
| stages: 0.6 Hz, 1 Hz, all | 93.2% | 0.976 / 1.001 / 1.020 | 0.946 / 0.987 / 1.044 |
| time shifts, then L2 | 83.5% | 0.958 / 0.996 / 1.005 | 0.990 / 1.018 / 1.016 |
| phase, then L2 | 80.0% | 0.908 / 0.951 / 1.005 | 0.992 / 1.026 / 1.022 |
| stages with the receivers' side | 93.9% | 0.984 / 1.005 / 1.027 | 0.979 / 0.996 / 1.076 |
| L2, the slow waves muted | 85.7% | 0.916 / 0.971 / 0.999 | 0.970 / 1.004 / 1.001 |
| stages, the slow waves muted | 89.2% | 0.972 / 0.995 / 1.003 | 0.966 / 1.009 / 1.004 |
| stages, the slow waves muted after 0.6 Hz | 91.3% | 0.973 / 0.995 / 1.017 | 0.947 / 0.991 / 1.031 |

Each cell is $\lVert m - m_\text{true} \rVert / \lVert m_0 - m_\text{true} \rVert$ over the
depth band (below 1, nearer the truth). Muting what arrives after a 600 m/s line
(`[[inversion.mute]]`; down-weighting to 0.1 does the same) stops $v_s$ turning away below
750 m and lets L2 improve $v_p$ down to 1 km, the only run nearer the truth over every free
node; but it also removes the low-frequency slow waves that made the unmuted stages the best
for $v_s$ above 1 km. Keeping them at 0.6 Hz and muting them above (`[[inversion.stage.mute]]`)
brings that back, at the cost of moving $v_s$ further away at 1–1.5 km: nothing tried recovers
$v_s$ below 1 km. Every choice here (the mute line, the stages, which variant does best) was
made on this part against its own true model, and the held-out western 6 km hasn't been run
yet. The research log ("Marmousi2" and the entries after it) has the details.

## Ocean-bottom data

An ocean-bottom survey records every airgun shot at each seismometer (OBS) on the seabed:
thousands of shots, tens of receivers, delivered as receiver gathers, a SEG-Y file an OBS and
component, a trace a shot. An inversion steps a run a shot and needs the same receivers for
every shot, so `vibe-rations gathers` turns the survey round by reciprocity (Aki & Richards
2002, §2.3): each OBS a source, every airgun shot a receiver of pressure. A hydrophone's
gather becomes an explosion at its OBS, a vertical geophone's a force down, a radial one's
(rotated to the line) a force along it. The airgun's signature and the constants (the bulk
moduli at the two ends, a geophone's polarity) are left to each source's wavelet until one is
estimated from the data; `scale` multiplies a gather's traces.

```bash
just gathers obs/gathers.toml --out out/obs
```

```toml
config = "line.toml"     # the run: grid, model, [time], [output] record_every; no sources or receivers
wavelet = { kind = "ricker", frequency = 5.0 }  # each OBS's source, for now
shot_key = "ffid"        # the header naming a trace's shot: "ffid" (bytes 9–12) or "source_point" (17–20)
shift = 0.0              # seconds added to every trace's times
# reduction_velocity = 8000.0   # undoes a reduced time scale, t − offset/v
# shot_depth = 10.0      # in place of the headers' source depth

[line]                   # the 2D section's line; left out, through the two OBS farthest apart
from = [142.1, 38.2]     # longitude and latitude (or x and y in metres)
to = [144.9, 38.6]
origin = 5000.0          # the run's x where `from` lies
units = "degrees"        # what the headers mean where they don't say (bytes 89–90 of 0); metres by default

[[gather]]
file = "obs/OBS01_hyd.sgy"
component = "p"          # "p", "vz", or "vx" (radial, positive along the line)
name = "OBS01"
# position = [142.5, 38.4, 5600.0]  # in place of the headers': map coordinates, depth below the sea
# shift = 0.0            # seconds, this gather's own
# scale = 1.0
```

Positions come from the trace headers (bytes 73–88, scaled by bytes 71–72, in the units of
bytes 89–90: metres, arc seconds, degrees, or degrees, minutes and seconds), depths from the
receiver's elevation or water depth and the source's depth (bytes 41–68, scaled by 69–70).
Points go on the line by their geodesic distances on WGS 84 (Vincenty 1975), and the command
says how far off it each lies. The shots, ordered along the line, are every source's
receivers, a shot at the mean of where its gathers put it. For each gather it writes
`observed/shot-NNN/` as `invert` reads it: `p.npy` (shots × samples), `time.npy` (the run's
labels for its samples) and `live.npy` (1 where the gather holds a trace for that shot, 0
where it has none, or a dead or silent one), sampled at the run's times with a sinc under a
Kaiser window (a 10 Hz Ricker wavelet from 2 ms to 0.5 ms within $4 \times 10^{-7}$ of its
peak). Besides: `survey.toml`, the sources and receivers to append to the configuration, and
`sources.csv` and `receivers.csv`, where each went. It reads SEG-Y rev 1 (Norris & Faichney
2002) and rev 0, either byte order, IBM or IEEE floats or integers, and refuses a 3D grid and
a configuration with sources or receivers of its own.

Five airgun shots run the field's way round, written as SEG-Y gathers, read back and run the
other way give the same traces to $1.6 \times 10^{-6}$ (hydrophone) and $2.8 \times 10^{-6}$
(geophone) of the peak (`receiver_gathers_become_the_reciprocal_runs_shots`; the research
log's "Ocean-bottom receiver gathers by reciprocity"). Three things to know:

- **A hydrophone between nodes near the seabed breaks reciprocity**, by 12% of the peak 5 m
  above it: its explosion spreads over water and rock, whose bulk moduli differ. Give it a
  `position` (map coordinates and depth) that puts it on a node in the water; `gathers`
  warns otherwise. A geophone may sit anywhere.
- **In 2D the time-dispersion transform spreads a record's end over it**: run longer than
  the window the data are compared over.
- **Not yet for field data**: the misfit doesn't read `live.npy`, so L2 would fit zeros
  where a gather has no trace; the wavelet isn't estimated; and an inversion holds every
  shot's observed traces (`memory --invert` counts them), 10.5 GiB for 75 OBS of 2,500 shots,
  60 s at 4 ms (`[output] record_every` thins them).

**GO_3D_OBS** (Górszczyk & Operto 2021) stands in for field data until there are some: a
visco-elastic model of a subduction zone, 175 km along dip, 100 km across and 30 km deep at
25 m, with $v_p$, $v_s$, $\rho$, $Q_p$ and $Q_s$. `just go-3d-obs` fetches its 2D samples
(five inlines 25 km apart, Seismic Unix files, 842 MB, checked against the authors' SHA-256
sums) into `data/go_3d_obs/` and makes model files of its central inline in
`examples/go_3d_obs/` (both git-ignored: the model is licensed CC BY-NC-SA 4.0, so neither
it nor what is made of it is committed). The whole model is 132 GB a parameter and isn't
fetched. `examples/go_3d_obs/line-true.toml` is an ocean-bottom line through that inline at
50 m, the field's way turned round: 29 OBS 6 km apart (the Japan Trench line's spacing,
Kakhkhorov et al. 2024), each an explosion on the last node of water above the seabed, and
airgun shots every 200 m, 10 m down, as receivers of pressure; `line.toml` inverts its data
for $v_p$ and $v_s$ from the rock smoothed over 2 km, $Q$ held, and `elastic-true.toml` and
`elastic.toml` are the same without $Q$, the stand-in to try first, on the GPUs;
`elastic-shift.toml` fits the first arrivals' time shifts before L2, in windows that
`windows.py` makes from the observed traces and the start's. What a 60 s record costs,
from `vibe-rations plan` and `memory --invert` (29 shots, 856 receivers):

| Grid | Highest frequency | With $Q$ | Cell updates a run | Gradient, CPU | Gradient, GPU | `invert` | `invert --gpu` |
|---|---|---|---|---|---|---|---|
| 50 m | 2.0 Hz | no | $4.9 \times 10^{10}$ | 2.5 GiB rebuilt | 0.75 GiB rebuilt | 5.1 GiB | 7.1 GiB |
| 50 m | 2.0 Hz | yes | $4.9 \times 10^{10}$ | 23 GiB | 12 GiB | 26 GiB | 12 GiB |
| 25 m | 4.0 Hz | no | $3.8 \times 10^{11}$ | 9.2 GiB rebuilt | 2.5 GiB rebuilt | 15 GiB | 37 GiB |
| 25 m | 4.0 Hz | yes | $3.8 \times 10^{11}$ | 126 GiB | 65 GiB | 133 GiB | 65 GiB |

The gradients are the true model's, the inversions at 50 m `line.toml`'s from its start.
The highest frequency is what 4.5 points per wavelength of the 445–474 m/s sediments under
the seabed allow. A gradient with $Q$ replays checkpoints, since a step in a medium that
attenuates can't be taken back; `invert --gpu` replays too unless `reconstruct = true`. One
OBS's 60 s at 50 m with $Q$ takes about 10 minutes on four cloud cores (84 Mcell/s).

## Numerics

**Equations.** With particle velocity $\mathbf{v}$, stress $\boldsymbol{\sigma}$, density
$\rho$ and Lamé parameters $\lambda$, $\mu$, the solver integrates

$$
\rho\,\partial_t v_i = \partial_j \sigma_{ij} + f_i, \qquad
\partial_t \sigma_{ij} = \lambda\,\delta_{ij}\,\partial_k v_k + \mu\,(\partial_i v_j + \partial_j v_i) - \dot{m}_{ij},
$$

with forces $f_i$ and moment-tensor sources $m_{ij}$ (Virieux 1986).

**Grid.** The interior nodes are padded by a halo as wide as the stencil's half-length.
Normal stresses, $\lambda$ and $\mu$ sit on the nodes; $v_x$, $v_y$ and $v_z$ half a node
along $x$, $y$ and $z$; shear stresses half a node along both their axes. Buoyancy is
averaged arithmetically onto the velocity positions and $\mu$ harmonically onto the shear
positions, so shear stress vanishes next to a fluid.

**Derivatives.** A stencil of half-length $L$ (order $2L$) approximates the derivative at a
staggered point $y$, half a node from the nodes around it, as

$$
\partial_x f(y) \approx \frac{1}{h} \sum_{n=1}^{L} c_n \Big[ f\big(y + (n - \tfrac12) h\big) - f\big(y - (n - \tfrac12) h\big) \Big],
$$

with Taylor coefficients in closed form,
$c_n = \frac{1}{2n-1} \prod_{m \ne n} \frac{(2m-1)^2}{(2m-1)^2 - (2n-1)^2}$; order 4 gives
Levander's $c_1 = \tfrac98$, $c_2 = -\tfrac1{24}$. Taylor coefficients are exact for the
longest waves and least accurate for the shortest, which set the grid. By default the
coefficients are instead *optimised* for the run, in the manner of Holberg (1987): for a
plane wave the operator gives $K(\xi) = 2 \sum_n c_n \sin\big((2n - 1)\xi/2\big)$ instead of
$\xi = k h$, and with leapfrog's time error removed (below) the phase error per node,
$\lvert \mathbf K \rvert - \lvert \mathbf k \rvert h$, is the whole error. The coefficients
minimise its largest value over every direction in 3D and every $\lvert \mathbf k \rvert h$ up
to the band $\beta = 2\pi / \text{ppw}$ of the run's shortest wavelength, weighted by
$(\lvert\mathbf k\rvert h/\beta)^{-2}$ so that longer waves keep Taylor-like accuracy, and
capped at $10^{-4}$ per node: if the band can't be had within that, it shrinks. They stay
exact for linear functions. Lawson's algorithm (Rice & Usow 1968) solves the minimax
problem; Zhang & Yao (2013) and Liu (2014) optimise staggered operators in related ways.
Receivers and sources interpolate with weights optimised the same way. The band depends on
the model's slowest wave, so an inversion should fix it with `optimised_for`.

**Stability.** The time step must satisfy

$$
\Delta t \le \frac{1}{v_{p,\max} \, \sum_n |c_n| \, \sqrt{\Delta x^{-2} + \Delta y^{-2} + \Delta z^{-2}}} .
$$

`just check` warns when the grid has fewer points per shortest wavelength than the order
needs (4 at order 8, 5 at order 4, 10 at order 2), taking the slowest wave (S, or P in
fluids) at $2.5 f_0$.

**Free surface.** Stress imaging on the $\sigma_{zz}$ plane (Levander 1988; Graves 1996):
$\sigma_{zz} = 0$ there, $\sigma_{xx}$ and $\sigma_{yy}$ are updated with
$\partial_z v_z = -\frac{\lambda}{\lambda + 2\mu} (\partial_x v_x + \partial_y v_y)$, and
$\sigma_{zz}$, $\sigma_{xz}$, $\sigma_{yz}$ mirror oddly across the surface. Velocities
mirror evenly. With that choice the discrete $z$-derivatives of stress and of velocity stay
negative adjoints of each other next to the surface, for any stencil length, so the scheme
conserves energy there.

**Time dispersion.** Leapfrog's whole time error is a warp of the frequency axis: the
stepped wavefield at frequency $\omega$ is the time-continuous one at
$\omega' = \frac{2}{\Delta t} \sin\frac{\omega \Delta t}{2}$, for every medium and stencil,
because nothing else in a step depends on time. So by default (`remove_time_dispersion`),
each source's samples are pre-warped before the run and each trace is un-warped after it
($\omega = \frac{2}{\Delta t} \arcsin\frac{\omega' \Delta t}{2}$), which leaves only the spatial
error in the traces (Wang & Xu 2015; Koene et al. 2018). On the staggered grid each signal
is warped about its own time stamps: forces enter at $n \Delta t$, moment tensors at
$(n + \frac12)\Delta t$, velocities are read at $(n + \frac12)\Delta t$ and stresses at
$(n + 1)\Delta t$. It is exact outside the absorbing layers; snapshots of the wavefield stay
warped. `remove_time_dispersion = false` opts out.

**Absorbing layers.** CPML (Komatitsch & Martin 2007) with $\kappa = 1$,
$\alpha = \pi f_0$, a quadratic damping profile $d(x)$ and the reflection coefficient of
Collino & Tsogka (2001). Along a free surface, CPMLs can grow without bound when surface
waves in a high-Poisson's-ratio medium run into them (Festa et al. 2005); the side layers then
also damp every field by $\exp(-p\, d\, \xi^3 \Delta t)$ per step, with $\xi \in [0, 1]$ the
depth into the layer and $p = 0.2$ (`pml_sponge`), in the spirit of the multiaxial PML of
Meza-Fajardo & Papageorgiou (2008). That damping isn't perfectly matched: where a stiff
layer traps surface waves along the sides for a whole record it sends part of them back
(LOH.1's radial envelope misfit rises from 4% to 14%), so set `pml_sponge = 0` when
$v_p/v_s$ near the surface is ordinary.

**Attenuation.** A model with quality factors (`qp`, `qs`) is visco-elastic: a generalised
standard linear solid (Emmerich & Korn 1987; Moczo et al. 2007), whose moduli relax through a
few mechanisms,

$$
M(\omega) = M_U \Big[ 1 - \sum_{l} Y_l\, \frac{\omega_l}{\omega_l + i\omega} \Big], \qquad
\frac{1}{Q} = \frac{\operatorname{Im} M}{\operatorname{Re} M},
$$

with relaxation frequencies $\omega_l$ spread evenly in $\log\omega$ over a band and weights
fitted so that $Q$ is nearly constant across it: within 5% over two decades with three
mechanisms, the default. Each mechanism is a memory variable of a strain rate, stepped by
the recursion that steps the absorbing layers' memory, with coefficients for which the
stepped modulus is exactly the one above at the frequency $\frac{2}{\Delta t}
\tan\frac{\omega \Delta t}{2}$. Bulk and shear moduli relax apart, each with its own $Q$
($Q_\kappa$ from $Q_p$ and $Q_s$; a layer without `qp` loses nothing in its bulk modulus).
The weights are a cubic in $1/Q$ with one set of coefficients for the model, so a node
stores its $1/Q$ and each mechanism six memory arrays. A medium that attenuates disperses:
the model's speeds are those at `reference_frequency`, lower frequencies run slower and
higher ones faster, and the time step follows the unrelaxed speeds. On the free surface
$\sigma_{zz} = 0$ fixes $\partial_z v_z$ with the memory as it stands. A run with three
mechanisms takes about twice the time and memory of the elastic one, 1.6–1.7 times the time
on a GPU (`plan` says how well $Q$ is held, and counts the memory); a model without `qp` or
`qs` runs as before, bit for bit.

Gradients, inversions, the Born run and the Hessian take such a model too, its quality
factors held while $v_p$, $v_s$ and $\rho$ change, each as exact as its elastic twin (the
research log's "Gradients and the Hessian in a medium that attenuates"). In a full space
the gradient is Born's sensitivity of the visco-elastic medium, built a frequency at a time
from Stokes's solution with complex speeds, to 0.01%, and an inversion follows that
theory's Gauss–Newton solution as the elastic one does (the log's "An inversion in a medium
that attenuates, against Born's solution"; the report's section on attenuation sets the two
side by side). The adjoint run is
the forward step again, and a relaxation commutes with its modulus, so the filter moves to
the adjoint side: the forward run's plain strain rates are summed against what the adjoint
run's own relaxations have made of its strain, and the way back needs none of the forward
run's memory (Fichtner & van Driel 2014 give such a medium's adjoint and kernels in
continuous form). The gradient is that of the model's speeds at the reference frequency,
through the unrelaxed moduli and through $Q_\kappa$, which follows $v_p$ and $v_s$ where
$Q_p$ is held. A step with memory can't be taken back (Komatitsch et al. 2016), so these
runs replay checkpoints, which hold the memory, and `--reconstruct` and `--surface` refuse
such a model.

The quality factors can be unknowns too (`parameters = ["qp", "qs"]`, beside the speeds or
alone; the log's "The quality factors as unknowns"). The gradient run's sums for $1/Q$ are
taken to a node's $1/Q_p$ and $1/Q_s$ with the speeds at the reference frequency held:
more loss then also means stiffer unrelaxed moduli, and the two effects nearly cancel, so
every term of that chain rule counts. The unknown is the change of $1/Q$ itself, which the
data are nearly linear in and which lets a node that loses nothing come to lose. Its bounds
are given as quality factors (`qp_range`, `qs_range`), and a third keeps the bulk
modulus's own $1/Q$ at or above zero, $v_p^2/Q_p \ge \frac43 v_s^2/Q_s$, below which the
scheme would hold it lossless. In the full space the gradient for $1/Q_p$ and $1/Q_s$ is
Born's sensitivity to 0.03% and 0.01%. There, a unit of $1/Q_s$ moves the data half as far as a unit
relative change of $v_s$ and nearly a quarter of a period apart, so the data tell the two
apart and find $1/Q_s$ as they find $v_s$. A unit of $1/Q_p$ moves them 0.003 to 0.06 as
far as $v_s$'s does, since forces radiate little P, and an inversion leaves $Q_p$ at its
start: a $Q_p$ that hasn't moved is no sign of one that is right. The Born run and the
Hessian's products take a change of $1/Q_p$ and $1/Q_s$ as well, exact against differences
of the traces and of the gradient, and in the full space the products are $J^T J$'s as
closely as the speeds' are wherever $1/Q_s$ changes. Probes and Newton's steps therefore
take the quality factors too, and the Hessian's block between nodes has rows and columns
for them, the products' to a few parts in $10^7$.

**Sources and receivers.** Receivers interpolate staggered velocities onto nodes from as
many values as the stencil spans, fewer near the edges of the grid, with weights optimised
like the coefficients; with Taylor coefficients they are Lagrange's (the cubic
$(-1, 9, 9, -1)/16$ at order 4).
Sources spread onto the staggered positions with the same weights, divided by the cell's
share of mass (half on the free surface). A source at a point
is therefore exactly the transpose of a receiver there, which is what back-propagating
residuals in FWI needs; reciprocity, $G_{ij}(\mathbf{x}_B, \mathbf{x}_A) = G_{ji}(\mathbf{x}_A, \mathbf{x}_B)$,
holds to $10^{-6}$.

## Accuracy

The scheme is a staggered grid, which is the right family for elastic waves: unlike
conventional (collocated) grids it stays accurate when $v_p/v_s$ is large, as in sediments
(Moczo et al. 2011). Within it, accuracy is mostly a matter of numerical dispersion, and the
choice that matters is the **stencil order together with the time step**.

The leapfrog time stepping is second order. For a plane wave the scheme's dispersion relation is

$$
\sin\!\Big(\frac{\omega \Delta t}{2}\Big) = \frac{v \Delta t}{h} \sqrt{\sum_{i} \Big( \sum_{n} c_n \sin\big((2n - 1) \tfrac{k_i h}{2}\big) \Big)^{2}} ,
$$

and the time error has the opposite sign to the fourth-order spatial error, so at a Courant
fraction of 0.85 the two partly cancel. That is what makes order 4 work well at a large time
step, and why longer stencils only pay off with a smaller one: $2M$-th order in space with
second order in time is second order overall (Liu & Sen 2011). That is, as long as the time
error stays in the traces; by default it doesn't (below).

L2 misfit against the exact solution after about ten dominant wavelengths of travel
(1800 m), measured with `just accuracy`, with the time error kept
(`remove_time_dispersion = false`):

| Waves | Points per shortest wavelength | Order 4, Courant 0.85 | Order 8, 0.4 | Order 8, 0.3 | Order 16, 0.3 |
|---|---|---|---|---|---|
| P (explosion) | 4.0 | 19% | 8.3% | 4.8% | 5.5% |
| S (point force) | 3.5 | 47% | 6.4% | 7.1% | 2.4% |
| S (point force) | 4.6 | 15% | 2.3% | 1.3% | 1.4% |

Higher orders at a Courant fraction of 0.85 are *worse* than order 4 (order 8 there: 40%
for P). For the same 1.3% S misfit, order 4 needs about 8–9 points per wavelength (at 0.5),
which costs about 3.4 times the compute and 5.5 times the memory of order 8 at 4.6. Speeds on
4 cores: order 4 about 220 Mcell/s, 8 about 160, 12 about 130, 16 about 105.

**Removing the time error**, the default (see "Numerics"; Wang & Xu 2015; Koene et al.
2018). The traces carry the spatial error alone, so a large time step costs nothing, and the
longer stencils, which the time error held back, come into their own. Misfit at 1800 m with
Taylor coefficients, Courant 0.85 with the transform unless marked:

| Waves | Points per shortest wavelength | Order 8, 0.3, time error kept | Order 8 (default) | Order 12 | Order 16 |
|---|---|---|---|---|---|
| P (explosion) | 4.0 | 4.8% | 4.0% | 2.9% | 2.9% |
| S (point force) | 3.5 | 7.1% | 8.8% | 2.0% | 0.69% |
| S (point force) | 3.9 | 2.9% | 3.9% | 0.63% | 0.19% |
| S (point force) | 4.6 | 1.3% | 1.2% | 0.17% | 0.12% |

Order 8 is as accurate as with the time error kept at 0.3, in 2.8 times fewer steps (a
little less on the coarsest grids, where its time and space errors had partly cancelled).
Order 16 at 3.5 points per wavelength halves order 8's misfit at 4.6 for about 0.55 of its
compute and under half its memory (and about a fifth of the compute of order 8 at 0.3 with
the time error kept). Snapshots stay warped, and FWI needs the transposed transform in its
adjoint sources.

**Optimised coefficients**, also the default (see "Numerics"). With the time error gone,
the spatial error is all that is left, and coefficients chosen for the grid's shortest
waves rather than its longest cut it severalfold. Misfit at 1800 m, Courant 0.85, time error
removed (Taylor → optimised):

| Waves | Points per shortest wavelength | Order 8 | Order 12 | Order 16 |
|---|---|---|---|---|
| S (point force) | 3.0 | 19% → 7.3% | 6.5% → 0.89% | 2.9% → 0.42% |
| S (point force) | 3.5 | 8.8% → 2.1% | 2.0% → 0.28% | 0.69% → 0.15% |
| S (point force) | 3.9 | 3.9% → 0.61% | 0.63% → 0.13% | 0.19% → 0.11% |
| S (point force) | 4.6 | 1.2% → 0.19% | 0.17% → 0.12% | 0.12% → 0.12% |
| P (explosion) | 3.5 | 7.8% → 2.8% | 2.8% → 2.2% | 2.2% → 2.2% |
| P (explosion) | 4.0 | 4.0% → 3.0% | 2.9% → 3.0% | 2.9% → 2.9% |

Below about 0.1% something other than dispersion sets the floor. The P waves here are
coarser than an elastic grid would make them (they would have $v_p/v_s$ times the S wave's
points per wavelength), and they come out as good as with Taylor's coefficients or better.
Order 12 at 3.0 points per S wavelength is more accurate (0.89%) than order 8 with Taylor
coefficients at 4.6 (1.2%), for about a quarter of the compute and 0.28 of the memory. The
larger $\sum_n \lvert c_n\rvert$ of optimised coefficients costs 4–6% more time steps.

**Gradients** (`just gradient-accuracy`). In a homogeneous full space a point force's field is
Stokes's solution, so the kernels of an L2 trace misfit are exact correlations (Tromp et al.
2005), and the solver's gradient can be split against them: what its wavefields get wrong
(*fields*: the exact correlations taken at the staggered positions and averaged as the solver
averages the model), and how the staggered grid samples the model (*grid*: those against the
kernel at the node). S waves 720 m (10.4 shortest wavelengths) from a force, the residual
against a medium 2% faster; error in the first Fresnel zone, default scheme:

| Points per shortest S wavelength | Trace | Gradient, fields | Gradient, grid | Along a smooth change |
|---|---|---|---|---|
| 3.5 | 0.96% | 0.26% | 4.2% | −0.46% |
| 4.6 | 0.06% | 0.05% | 2.7% | −0.33% |
| 6.9 | 0.01% | 0.01% | 1.2% | −0.16% |
| 8.7 | 0.01% | 0.02% | 0.77% | −0.09% |

At the defaults the wavefields' error in the gradient is no larger than in the traces (with
order 4 or the time error kept it is 1.3–1.7 times larger), and removing the time
error takes it out of the gradient too (kept, at 4.6 points per wavelength: 8.4% at a Courant
fraction of 0.85, 1.0% at 0.3; removed: 0.05% at either). What remains is the grid's: a
node's ρ and μ stand for the averages around it, not a point, which differs from the point
kernel by $O(h^2)$ (vs, above; none for vp, whose λ sits on the node; 11% for ρ at 3.5 points
per wavelength) and costs a smooth change of the model 0.1–0.6%. Order 4 at 4.6 points per
wavelength gets 11–16% of its gradient wrong.

Rules of thumb:

| Purpose | Settings | Points per shortest wavelength |
|---|---|---|
| Waveform fits (FWI); the default | order 8, optimised, Courant 0.85, time error removed | $\ge 3.5$–$4$ |
| Waveform fits, cheapest | order 12–16, optimised, Courant 0.85, time error removed | $\ge 3$ |
| Quick looks | order 4, Courant 0.85 | 6–8 |
| Time error kept (wavefields, not traces) | order 8, Taylor, Courant 0.3 | $\ge 4.5$ |

What higher orders don't fix, from the literature and our measurements:

- **Interfaces.** Measured with plane waves at normal incidence (`just interfaces`; the
  research log's "A planar interface"). Sampled at the nodes, an interface acts midway
  between the last node above it and the first below, wherever it lies: a
  layer's top on a node reflects $h/v$ early, a first-order error (reflection misfit 35% for
  P and 57% for S at 20 and 11.6 points per wavelength at $f_0$). Midway between nodes the
  error is second order (0.72% and 7.5%) and the same at orders 4 to 16, so longer stencils
  gain nothing there. Band-limiting the model to the grid (Mittet 2017), density and the
  compliances, makes the reflection independent of where the interface falls (1.2% and
  12.6%, second order): `[model] interfaces = "band-limited"`, the default (`"nodes"`
  samples the layers at the nodes). Its overshoot makes a few nodes beside an interface
  faster than either layer, so $\Delta t$ is up to about 8% shorter.
- **The free surface.** Stress imaging is second order, so surface waves need finer grids
  (Kristek et al. 2002); Mittet (2002) gives a free surface suited to long stencils.
  Measured against Lamb's problem, Pekeris's (1955) closed form for a vertical force on a
  Poisson solid (`just accuracy lambs_problem_on_finer_grids`; the research log's "The free
  surface against Lamb's problem"), the surface's vertical velocity misfits by 15–28% at the
  default's 4.6 points per shortest S wavelength, 10.6 per Rayleigh wavelength at $f_0$: the
  Rayleigh wave runs about 1% fast and its swing is about 5% too large. It takes some 40
  points per Rayleigh wavelength to get within 4%, and the stencil's order doesn't help: the
  free surface, not the stencil, is the error for surface waves. The excess is how sources
  and receivers on the surface read $v_z$: mirrored evenly, it has a kink at the surface, so
  each end reads it as if from $0.34\,h$ below and over-reads by about 11% per unit $kh$ of
  the Rayleigh wave (`just accuracy the_free_surface_excess_by_frequency_and_depth`); at
  $h/2$, where $v_z$ lives, there is none. `[boundary] surface_slope = true` continues the
  mirrored fields with their slope, estimated from six values below, instead: about 2.5% per
  unit $kh$ is left at each end, and Lamb's misfit at 2.5 m falls from 3.3–3.8% to 1.3–2.3%.
  It is off by default: it misreads waves whose vertical wavenumber passes about 1.1 per node,
  reaches six nodes down (an interface there spoils it), and moves the P-doubling test from
  2.52% to 2.85% at 10 m against its approximate reference (the research log, 2026-11-23). (The P-doubling test's 2.5%
  is mostly its reference, which doubles the P wave as if it were plane.)
- **Absorbing layers.** Longer stencils reach further across the layers' inner edge:
  with the time error kept, reflection rises from $1.5 \times 10^{-4}$ of the peak at
  order 4 to $3.9 \times 10^{-4}$ (about $-68$ dB) at order 8. At the default it is
  $1.7 \times 10^{-4}$.
- **Source and receiver positions.** They sit where they are, between nodes too: a receiver
  reads, and a source spreads onto, the values around it along all three axes with the
  stencil's own interpolation, Lagrange's for Taylor coefficients and optimised over the same
  band for optimised ones (Hicks 2002 does the same with windowed sincs). Snapped to nodes,
  as they were, receivers 0.4 of a node off cost 8–18% misfit against Stokes' solution at 6.9
  points per S wavelength; placed exactly, 0.001–0.007%, as on the nodes.

Optimised coefficients gain little while the time error remains, which is why they only
became worthwhile with the transform. Coefficients optimised for time and space together
(Liu & Sen 2011) only hold for one wave speed, which breaks down in heterogeneous models.

## Verification

`tests/physics.rs` checks whole simulations against independent answers (Aki & Richards
2002, §4.2–4.3), at the default (order 8, optimised coefficients, Courant 0.85, time error
removed) unless stated:

| Test | Result |
|---|---|
| Explosion in a full space against the analytic solution (near and far field), 100–250 m | 0.005–0.007% L2 misfit (Taylor coefficients 0.002–0.006%) |
| Point force against Stokes' solution: along, across and diagonal to the force | 0.001–0.005% (Taylor 0.001–0.008%) |
| The same with the time error kept, at Courant 0.3 | 0.03–0.09% |
| A P wave doubling at the free surface above a buried explosion | 2.5%, mostly the reference's (see "Accuracy") |
| Lamb's problem: a vertical force on the surface of a Poisson solid, the surface's vertical velocity against Pekeris (1955) at 150–330 m | 15–28%: the Rayleigh wave about 1% fast and 5% large (see "Accuracy") |
| Plane P and S waves at normal incidence on a planar interface midway between nodes, against the exact reflection and transmission | reflected 0.72% (P) and 7.5% (S), transmitted 0.08% and 0.44%; a layer's top on a node reflects $h/v$ early (see "Accuracy") |
| Absorbing layers against a domain too large to reflect, without / with a free surface | 0.017% / 0.19% of peak |
| Reciprocity in a layered model with a sphere, one end on the free surface (orders 4 and 8) | $\le 8 \times 10^{-7}$ of peak |
| Dot-product test of the adjoint run, $\langle F w, \tilde d \rangle = \langle w, F^{T} \tilde d \rangle$, every component, rigid or absorbing walls (orders 4 and 8) | $\le 8.3 \times 10^{-8}$ |
| Gradients with respect to $v_p$, $v_s$ and $\rho$ against finite differences (Richardson-extrapolated), every node outside the layers perturbed down the gradient, with $\Delta t$ and the layers held (orders 4 and 8; and rigid walls with a water layer and uneven spacing) | $\le 7.4 \times 10^{-5}$ ($v_p$ and $\rho$: $\le 1.2 \times 10^{-5}$) |
| 9 s with a water layer, soft sediment and a free surface (orders 4 and 8) | drains to $\le 3 \times 10^{-6}$ of peak |
| With attenuation ($Q_p = 50$, $Q_s = 25$): the explosion and the point force against the same solutions with the stepped mechanisms' complex speeds, summed over frequency | 0.004–0.007% and 0.002–0.008% (the elastic solutions are 5–19% off) |
| Plane P and S waves through $Q_p = 60$, $Q_s = 30$: $Q$ and phase speed at 5, 10 and 20 Hz from two planes' spectra | $Q$ within 0.1% of the mechanisms' and 4.3% of the model's, the speeds within $4 \times 10^{-5}$ |
| With attenuation (every layer and a sphere with a $Q_p$ and a $Q_s$ of their own, $Q_s$ 15–80): the dot-product test, gradients against finite differences, the Born run against differences of the traces and the Hessian's product against differences of the gradient, as without | $\le 7.7 \times 10^{-8}$; $\le 6.9 \times 10^{-5}$ ($v_p$ and $\rho$: $\le 1.6 \times 10^{-5}$); $\le 1.1 \times 10^{-4}$; $\le 3.1 \times 10^{-5}$ |
| The gradient for the quality factors, $1/Q_p$ and $1/Q_s$ at every node, against finite differences in the same four models, and the inversion's for them, alone and beside the speeds | $\le 3.9 \times 10^{-5}$ ($1/Q_s$: $\le 1.1 \times 10^{-5}$); $3.0 \times 10^{-5}$ and $1.9 \times 10^{-5}$ |
| The Born run and the Hessian's products for a change of $1/Q_p$ or $1/Q_s$ alone, in three of those models, against differences of the traces and of the gradient (the better of plain and extrapolated, as round-off sets them), and the gradient as the Born run's transpose | $\le 2.4 \times 10^{-4}$; $\le 9.0 \times 10^{-5}$; $\le 1.8 \times 10^{-7}$ |
| 2D: a line explosion and a line force against their closed forms (`tests/common/line.rs`), 100–250 m | 0.002–0.006% and 0.0002–0.0005% |
| 2D: reciprocity, the dot-product test, gradients, the Born run and the Hessian's products, as in 3D | as accurate as in 3D or better (the research log's "A 2D solver") |
| The Hessian between chosen nodes from one Born run per column (`hessian_block`) against whole products, with a free surface and water, in 3D and 2D | $\le 2.1 \times 10^{-7}$ of the matrix ($\le 1.0 \times 10^{-7}$ with attenuation) |

Beyond closed forms, `examples/loh1.toml` is LOH.1, the layer-over-half-space test of the
PEER/SCEC validation of 3D codes (Day et al. 2001), compared with its frequency–wavenumber
reference solution (`examples/loh1/fetch.sh` fetches it). At the station 10 km from the
epicentre the envelope and phase misfits of Kristeková et al. (2006) are 2.0–4.1% and
1.1–1.5% on the example's 50 m grid, and 1.2–2.8% and 0.4–0.7% at 25 m. The report's
benchmarks section sets these beside published codes' (`just report-run benchmarks/loh1`;
the research log's entry of 2026-11-30). It also runs a second code on the same test, SW4
(Sjögreen & Petersson 2012; `examples/loh1/sw4.sh` builds it). At their finest grids both
codes' traces are larger than the reference by about the same, 1.1–1.7% for SW4 and
0.8–2.2% for this solver (the log's entry of 2026-12-02). A second reference, computed with
Axitra (Cotton & Coutant 1997; `examples/loh1/axitra.sh` builds it), shows why: the
organisers' file is about 2 ms late and 1.2–1.9% small. SW4 converges to Axitra's traces,
and so does this solver once an error of first order, most likely the free surface's, is
extrapolated away,
to within 1% at all ten stations (`benchmarks/loh1-axitra`; the log's entry of 2026-12-08).

`examples/loh3.toml` is LOH.3, the same test with attenuation ($Q_p = 120$, $Q_s = 40$ in the
layer, 155.9 and 69.3 below, the speeds given at 2.5 Hz), and `examples/loh3/compare.py`
compares a run with two references for an exactly constant $Q$: the organisers' file
(`examples/loh3/fetch.sh`) and Axitra's, a discrete-wavenumber code (Cotton & Coutant 1997;
`examples/loh1/axitra.sh` builds it). Against Axitra the 50 m grid's envelope and phase misfits
are 1.6–2.5% and 1.2–1.6%, and 1.4–1.7% and 0.9–1.1% at 33 m; the two references themselves
differ by 4% in amplitude (the log's entry of 2026-12-09). The report's section "A medium
that attenuates" has the test on five grids, from 100 to 25 m, beside the closed forms and
the cost on a GPU (the experiments `attenuation/*`).

## Towards elastic FWI

Planned next, following Fichtner (2011), ch. 7–11:

1. **Adjoint wavefield** (done: `src/adjoint.rs`). The residuals go back into the forward
   solver, stepped in reversed order, through the transpose of the receivers: a velocity
   residual as a unit force, a pressure residual as an isotropic stress source (Tarantola
   1984; Tromp et al. 2005; Fichtner et al. 2006). Because the scheme is self-adjoint, this
   is the exact transpose of the discrete forward run, not just of the wave equation: the
   dot-product test holds to $10^{-7}$ with the source and receivers clear of the absorbing
   layers.
2. **Gradients** (done: `src/gradient.rs`). Zero-lag correlations of the forward and
   adjoint wavefields for $\lambda$, $\mu$ and $\rho$, reparametrised to $v_p$, $v_s$ and
   $\rho$ (Köhn et al. 2012 on the trade-offs), taken through the solver's own material
   averaging and free surface, so they are the gradient of the discrete run: finite
   differences agree to $10^{-4}$ outside the absorbing layers. The forward field is replayed
   exactly from checkpoints for now.
3. **Forward wavefield during the adjoint run** (done: `gradient --reconstruct`,
   `Strategy::Reconstruct`). The interior scheme is time-reversible, so the field is rebuilt
   backwards (`Solver::step_back_with`) from a band saved around the layers, as deep as the
   stencil reaches (Dussaud et al. 2008; Aaker et al. 2020), instead of replayed from
   checkpoints. Saved for the whole run, the band needs more memory than checkpoints on
   small grids ($B N$ against $\sqrt N$) and less on large ones; saved for segments, each
   replayed from a checkpoint at its start, it halves a gradient's memory on
   `examples/layered.toml` (1.68 against 3.64 GiB) and cuts it by two thirds on a
   $1001 \times 1001 \times 401$ grid, for about 15% more time. It isn't bit-exact, so
   `gradient` replays checkpoints unless asked; an inversion alone on the CPU rebuilds by default
   (`[inversion] reconstruct`, since 2026-11-24, when five iterations on
   `examples/marmousi2/central.toml` matched the checkpointed ones to about $10^{-5}$ of the
   update, in 2.44 against 4.41 GiB). The alternative of Mittet (1994) in Aaker et al.'s
   velocity–stress form (Geophys. J. Int., 2020) rebuilds the field inside a closed surface
   one node wide from six values per surface node recorded on it, a quarter to a fifth of the
   band's (`gradient --surface`; research log, "Rebuilding inside a surface"). It is exact at
   second order, but at order 8 its gradient is off by $3 \times 10^{-4}$ to
   $2 \times 10^{-3}$ of its largest value, a thousand times the band's, and it needs its
   faces clear of the sources, the layers and the seabed, so the inversion keeps the band.
4. **Error propagation.** How numerical error in the forward field (dispersion, the
   interface, free-surface and boundary errors above) and in the reconstruction carries into
   the adjoint field, the gradient and the inversion. The reconstruction's part is measured
   (research log, "Rebuilding the forward wavefield backwards"; `just drift`): it is
   single-precision round-off, $10^{-7}$–$10^{-6}$ of the gradient's largest value, growing
   while the rebuilt field is loud rather than with run length, order or time step, and the
   layers and the free surface add nothing to it. The dispersion's part is measured in a
   homogeneous full space against the exact kernels (`just gradient-accuracy`; research log,
   "The gradient against the exact kernels"; "Gradients" under "Accuracy" below): at the
   defaults the wavefields put 0.26% into the gradient at 3.5 points per shortest S wavelength
   and at most 0.05% from 4.6, and the time-dispersion transform takes the time error out of
   the gradient as it does out of the traces. Still to measure: interfaces and the free
   surface, which have no closed-form kernels, against finer grids.
5. **Misfits and adjoint sources** (done: `src/misfit.rs`). L2 waveforms; cross-correlation
   time shifts (Luo & Schuster 1991), with the exact derivative of the parabola-refined
   shift rather than the shifted-copy approximation (Tromp et al. 2005), which was 45% off
   for traces of different shape; and the time–frequency phase misfit (Fichtner et al. 2008),
   regularised so that it stays smooth where the synthetic lacks an arrival. Each is an exact
   function of the samples; the inversion's gradient matches finite differences to
   $4.4 \times 10^{-7}$ (filtered L2) and $4.2 \times 10^{-6}$ (phase), and the time shifts to
   $1.3 \times 10^{-4}$, round-off in their single-precision traces (their derivative jumps
   where a correlation's peak moves to the next lag). Mutes and windows by time and offset
   (`[[inversion.mute]]`), fixed weights on observed and synthetic traces alike, keep the
   gradient exact ($8.7 \times 10^{-7}$ for muted, filtered L2; $2.6 \times 10^{-5}$ for
   windowed time shifts).
6. **Optimisation** (L-BFGS and frequency continuation done: `src/inversion/`).
   Preconditioned L-BFGS (Nocedal 1980; Liu & Nocedal 1989) on relative model changes, with
   bounds and an Armijo line search; each source a shot; the illumination (Shin et al. 2001)
   as preconditioner. Frequency continuation (Bunks et al. 1995) in stages, each low-pass filtering observed and synthetic traces with a zero-phase
   Butterworth filter, which is its own transpose. A factor per parameter on the
   preconditioner (`[inversion.scale]`), which is a change of variables, to curb density's
   cross-talk. The receivers' side of the illumination (`receiver_runs`), from runs that send
   from every receiver at once with random signs (Krebs et al. 2009), multiplies the
   sources' side, as in the approximate Hessian's diagonal (Plessix & Mulder 2004).
7. **Born modelling and the Hessian** (done: `src/born.rs`, `src/hessian.rs`; the research
   log's "The Hessian"). Hessian-vector products with their second-order terms, for
   truncated-Newton FWI (Métivier et al. 2013), and the matrix between chosen nodes.
8. **Attenuation** (done: "Attenuation" under "Numerics"). Gradients, the Born run, the
   Hessian and inversions in a visco-elastic medium with $Q$ held, on the CPU and on a
   GPU's kernels, and $Q_p$ and $Q_s$ as unknowns of the inversion, with the Born run,
   the Hessian's products and its block between nodes for a change of them.
9. Later: source estimation.

## Licence

BSD 3-Clause; see [LICENSE](LICENSE).
