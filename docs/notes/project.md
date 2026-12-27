# Notes on the project: machines, memory plans, releases, the report and its studies, LOH.1

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **The studies are out of `tests/`** (`studies/`, 2026-12-08, after the review of the
  code's quality). Nineteen of the 23 files in `tests/` were studies, ignored tests that run
  experiments when asked, and `cargo test` built every one of them: 309 s of a test build on
  four cores against 125 s for the tests alone. They are now test targets of the same
  package with their files in `studies/`, each named in `Cargo.toml`; `test = false` keeps
  `cargo test` from building them, except the five whose files hold checks that must still
  run with the gate (analytic_inversion, gradient_accuracy, hessian_posterior,
  marmousi2_study, staircase), so a test build takes 179 s. Not a crate of their own, as the
  review proposed: a crate's tests run from its own directory and are named with `-p`, so
  every study's paths into `examples/` and `out/` would have moved, and so would every
  command in the justfile, the report's manifests and appendix, and the research log.
  Here `cargo test --release --test <study> <case> -- --ignored` is what it was, run from
  the root. They still share `tests/common` with the physics tests (`#[path]`), and
  `studies/posterior` and `studies/staircase` among themselves. **clippy's `--all-targets`
  leaves out a target with `test = false`**, and so does any run that adds `--tests`: `just
  lint` checks them in a run of its own, `cargo clippy --release --package vibe-rations
  --test '*'`.

- **Releases** (`just release <version>`, `.github/workflows/publish.yaml`, 2026-12-04),
  after the maintainer's Innby: on the host, from `main` as it is on GitHub (a commit of
  one's own would reach `main` without a pull request, so the recipe refuses it), the
  version set in both crates (`just lint` checks they agree, and the images' job refuses a
  tag that names another), and a signed tag whose message is the notes, a line per
  first-parent commit, so each merged pull request is one line. Both images build in one
  workflow so the release can come last: one that's there has both images. `latest`
  follows `main`, as in Innby, not the newest release; metadata-action would hand it to a
  release tag, hence `flavor: latest=false`. The deployment (`deploy/kubernetes`) runs the
  page's image alone.

- **Count bytes in 64 bits: the browser's WebAssembly is 32-bit** (found 2026-12-01 making
  `memory::preview`). `usize` is 4 bytes there, and release builds wrap on overflow, silently.
  `gradient::reconstruction_segment` chose a gradient run's segment length from sums of bytes
  in `usize`, which wrapped round for any 3D grid: in the browser the explosion's inversion
  took 97 checkpoints of 6-step segments, 4.51 GiB, where natively it takes 4 of 118 steps,
  0.78 GiB, so the page refused it (and `layered`'s, 4.77 against 2.01 GiB). Sizes in
  `memory.rs`, `Band::size`, `Surface::size` and `npy::file_len` are now `u64`, so the page
  plans any run (`plan` counts 2000³ nodes exactly); `wasm.test.mjs` checks the browser's
  inversion estimate against `plan --json`'s, part by part. Indices stay `usize` (4 bytes in
  the browser, 8 natively), and the estimates count them so. A plan must not walk the steps
  either (M3 review): `reconstruction_segment` tried every segment length, so a long
  `duration` froze the page for 27 s and `plan` for minutes; it now tries the ~2√N counts of
  segments, and a run of more than `simulation::MAX_STEPS` (u32::MAX) steps, or an infinite
  duration, is refused. Nor walk the nodes: a layered model's extremes came from a profile of
  every depth (24 bytes each, kept in the page's heap for good, a panic past 9e7 depths); they
  now come from the few depths that differ (`model::Layers::distinct`), and padded counts
  add each axis's halo in 64 bits.

- **The report's verification studies** (`studies/verification.rs`, `just verification
  [name]`, the report's `verification/*` experiments; the log's 2026-11-30 entry). One
  ignored test per experiment, written through `tests/common/report.rs`; `tests/physics.rs`
  and `studies/gradient_accuracy.rs`'s `by_grid_spacing` record theirs the same way. What they
  taught: (1) **a Ricker wavelet with the default delay $1.2/f_0$ starts at
  $1.9 \times 10^{-5}$ of its peak**, a step the grid can't carry, which floors every misfit
  at about that whatever the order or spacing: a convergence study needs $1.6/f_0$
  ($5 \times 10^{-10}$). (2) Grazing reflections floor a 3D survey along a line at $10^{-4}$
  to $6 \times 10^{-4}$ unless its layers are 360 m thick; in 2D 480 m is cheap and the floor
  is $10^{-5}$. (3) Taylor stencils of order 2, 4 and 8 converge at 2.00, 3.99 and 7.85 (2D;
  7.55 in 3D, whose floor ends the fit a grid earlier). Orders 12 and 16 reach the floor on
  grids of 3–6 points per shortest wavelength, before their slopes settle (10.4 and 12.0):
  lower bounds, not a fault. (4) **Along a free surface the side layers' plain damping
  (`pml_sponge`) is the whole of their extra reflection**: at 20 nodes $1.7 \times 10^{-4}$
  of the direct wave's peak with it and $5.9 \times 10^{-6}$ without, against
  $6.8 \times 10^{-6}$ with no free surface (LOH.1, below, shows it on trapped surface
  waves). (5) Lamb's misfit with the mirror converges at order 1.1–1.5, not 2: the early
  arrival is second order (1.2% of the travel time at 10 m, 0.09% at 2.5 m), the swing's
  excess barely shrinks (4.9% to 3.3%); with `surface_slope` 1.8. (6) The measured phase
  velocity is the von Neumann relation's to $2.4 \times 10^{-5}$ (order 2) and
  $5 \times 10^{-7}$ (order 8), and the growth per step 1% above the stability limit
  1.28–1.31 against $(s + \sqrt{s^2 - 1})^2 = 1.33$. (7) Every experiment of
  `studies/verification.rs` lists the file under `depends`, so a change to any test makes all
  twelve stale, 75 minutes to rerun on 4 cores: change it in one commit, then `just
  report-run --stale`. (8) `verification/gpu` runs on the host of a machine with a card
  (`gpu.py`: the files of five runs through CUDA and OpenCL against the CPU's, and the
  library's nine tests which need a card, the Hessian's among them). A card's test passes
  idly without a card, so `gpu.py tests` counts one only if it names a device with the CPU's
  arithmetic and skips nothing. **Run as another user than the checkout's owner** (root on
  gauss), git refuses the repository and `report.py run` stops with git's message before it
  makes anything (it once wrote provenance with no commit and no hashes, without complaint):
  give that process `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory
  GIT_CONFIG_VALUE_0=<checkout>`.

- **LOH.1 against its reference** (`examples/loh1.toml`, `examples/loh1/fetch.sh`, the
  report's `benchmarks/loh1*` experiments; the log's 2026-11-30 entry). The first check
  against an independent reference on a community's problem (Day et al. 2001): at the last
  station, 10 km out, the example's 50 m grid has envelope misfits of 2.0–4.1% and phase
  misfits of 1.1–1.5% (Kristeková et al. 2006), and 1.2–2.8% and 0.4–0.7% at 25 m. What it
  taught: (1) **the plain damping (`pml_sponge`, on by default along a free surface)
  reflects surface waves trapped in a layer**: the radial envelope misfit went from 4.1 to
  14.0% at 50 m and the traces 8% off; set it to 0 where the near-surface's $v_p/v_s$ is
  ordinary. (2) **Sampled at the nodes, the interface costs 11 times the phase misfit**
  (1.3 → 14.3%): band-limited layers matter most where surface waves run far along an
  interface. (3) A record cut where the compared window ends is up to 2.2% of the peak off
  in its last samples (the time-dispersion transform's un-warp), so run a second longer
  than is compared. (4) The 12 × 14 × 5 km box gives the described 36 × 38 × 17 km box's
  traces to 0.09%. (5) **The traces converge to 2–4% (L2) from the reference, 1–2% larger,
  and so do a second code's** (SW4, `examples/loh1/sw4.sh`, the experiments
  `benchmarks/loh1-sw4`, `loh1-sw4-fine` and `loh1-codes`; the log's 2026-12-02 entry).
  The reference also holds a signal before any wave can arrive (1.6% of its radial norm), so
  a part of the gap is the reference's: don't read an L2 misfit below about 4% there as
  either code's error. SW4 needs 60-point super-grid layers (its default 30 moved its traces
  by 1.0–1.7%). (6) **A second reference settles the gap** (Axitra, a discrete-wavenumber
  code, `examples/loh1/axitra.sh`, the experiment `benchmarks/loh1-axitra`; the log's
  2026-12-08 entry): the organisers' file is about 2 ms late (a quarter of its sampling)
  and 1.2–1.9% small, with its early signal; SW4 at 25 m lies within 0.7% of Axitra; and
  the solver's error has a part of first order (most likely the free surface's, not yet
  isolated), so its limit needs a first-order term (from 50, 33.3 and 25 m it comes within
  1% at all ten stations, where the second-order limit stalls at 2%). Its horizontal error grows with offset, its vertical
  one doesn't. Axitra's $z$ is up and its first elementary source is Mxy + Myx with
  coefficient $+M_0$ (checked against the full-space closed form to 0.07%); build it with
  `-O2`, not its Makefile's `-Ofast`. `benchmarks/loh1` and `loh1-fine` keep every station
  (`stations.csv`, `loh1-stations.py`) for it. The reference file, SW4 and Axitra are GPL:
  fetched (and built) into git-ignored `data/loh1`, checked, never committed. The SW4 and
  Axitra experiments are `solver = false`, so a change to `src` leaves them current. Envelope
  and phase misfits are computed in `report/experiments/benchmarks/loh1.py` as ObsPy does,
  with the standard library (ObsPy's percentages to 0.01). `examples/loh1.toml`,
  `fetch.sh` and `loh1.py` are what the experiments depend on (the SW4 ones import
  `loh1.py`): a change to any makes about four hours of report data stale, so settle them
  before a rerun.

- **The solver report** (`report/`, `just report`, 2026-11-28; `report/README.md` has the
  conventions). Its numbers, tables and figures come from experiments: a manifest of commands
  per experiment, the results reduced to small text files and committed with the commit,
  commands and machine that made them, so the PDF builds in seconds without a simulation and a
  rerun after a solver change shows as a diff of numbers. An experiment goes *stale* when
  `src`, the Cargo files, its manifest or what its manifest lists under `depends` differ from
  what its data were made from; the PDF marks those. So the order is: commit the code, `just
  report-run <name>`, commit `report/data`. Tests and scripts write report data only where
  `VIBE_RATIONS_REPORT_DATA` points, never into `report/data` by themselves. Figures are
  pgfplots reading the CSVs and the Python is the standard library's, so the report needs TeX
  and nothing else beyond the dev container; the bibliography is `docs/references.bib` itself.
  No host names go into provenance (the repository is public): the machine is its processor,
  threads, memory and system, with `VIBE_RATIONS_REPORT_MACHINE` for a label such as `gauss`.

- **gauss, the simulation machine** (`deploy/simulation-host/`, 2026-11-22). A 6-core Xeon
  E5-1650 v3 with 62 GiB on Debian 13, reached as root by `ssh gauss`: the solver server
  (`--remote gauss`, `just tunnel gauss`) with its runs on the 2 TB data disk
  (`/srv/data/runs`), and a clone with its dev container in `/srv/data/vibe-rations` for the
  studies, which can use the memory the Mac's container hasn't got (the whole Marmousi2
  section's gradient, 15 GiB). It ran `examples/layered.toml` at 90 Mcells/s from the image,
  104 built for its CPU (AVX2), half the Mac's native speed: it frees the Mac rather than
  outruns it. Since the run-time AVX2 and the bands (2026-11-25) either build runs it at
  111. Its GTX 1080 runs the forward step at 446–664 (above). Record everything installed
  there in its README; `setup.sh` must stay able to redo it. `just mac` removes the old binary before copying the new: macOS killed one
  rewritten in place (SIGKILL, exit 137).

- **Run natively on the host** (`just mac`, 2026-11-22). The dev container is a Linux VM
  limited to 8 CPUs and 24 GiB of the maintainer's 10-core Mac (4 and 8 GiB until
  2026-11-23), so long runs, gradients and inversions are faster on the host. `just in mac` cross-compiles the CLI for
  `aarch64-apple-darwin` in the container with `cargo zigbuild` (zig as the linker, pinned in
  `.devcontainer/Containerfile` from PyPI's `ziglang` by version and wheel hashes, since no
  Apple SDK is needed for a pure-Rust binary that links only libSystem), with
  `MACOSX_DEPLOYMENT_TARGET=11.0`; then `out/mac/vibe-rations <command>` on the host. zig
  signs it ad hoc, which arm64 macOS requires. rustc warns that it can't find the macOS SDK
  (`xcrun`): expected. Keep the dependencies pure Rust (no TLS, no C) or this needs the SDK.
  `just lint` clippy-checks the macOS target too, since `memory::available` has a macOS
  branch (`vm_stat`: free, inactive, speculative and purgeable pages) that Linux builds never
  compile. Measured on the M1 Max: `examples/layered.toml` at 212 Mcells/s against the
  container's 156 (10.4 s against 15.2 s; 134 on 4 threads, 200 on 8, so memory bandwidth
  flattens it). The traces match the container's to 6e-12 of the peak but not bit for bit:
  dt differs in its last bit, most likely from macOS's maths library in the optimised
  coefficients' design, so don't expect bit-for-bit agreement between a Mac and a Linux run.
  Run long jobs there under `caffeinate -i` (or `caffeinate -i -w <pid>` for one already
  running): the Mac idle-sleeps and pauses them, as it did for 3.5 hours of an `l2` study on
  2026-11-26. Rust's `Instant` on macOS leaves the sleep out; `/usr/bin/time` doesn't.

- **Memory is counted before it is allocated** (`memory::estimate`, `vibe-rations memory`).
  It shares `simulation::timing` with `Simulation::new`, takes the model's extremes from
  `Model::extremes` (layers, spheres, or `.npy` files streamed), and must stay exact:
  `counts_what_a_run_allocates` compares it with the arrays a real run holds. When a run
  gains a large array, add it to `memory::Plan` and to `Solver::memory_bytes`. `run` and
  `check` refuse runs larger than `MemAvailable`; the web app refuses runs over 4 GiB less
  128 MiB (`LIMIT` in `web/src/lib.rs`, which its memory line shows, so the two agree), and
  counts no volume snapshot there, since it writes none. **Set-up frees no block the size of
  the grid** (`web/tests/setup_heap.rs`): WebAssembly's heap never shrinks, and a freed
  temporary leaves a hole later arrays may not fit. `Material::new`'s 16 bytes a node of
  f64 temporaries did that, and the threaded page ran out of memory setting up runs 50 MB
  under the limit (the 2026-11-29 review): its heap after set-up was 180 MiB over the run's
  3.79 GiB against 8 MiB in the single-threaded build. Without them it is 36 MiB over, and a
  run 7 MB under the limit sets up and steps in a heap of 3994 MiB of 4096
  (`WEB_E2E_HEAVY=1 just web-e2e`, `web/e2e/limit.test.mjs`). A volume snapshot briefly needs 32
  bytes per node (a node list, values and shading), which could be cut. A gradient run (`Plan::gradient_memory`, `memory --gradient`, checked by
  `gradient` before it allocates) holds the adjoint's solver, residuals, checkpoints and a
  replayed segment besides: about $42\sqrt N$ bytes per padded node at the default interval,
  25 times the forward run for `examples/layered.toml`. `counts_what_a_gradient_run_allocates`
  compares it with `gradient::Run::memory_bytes`, which sums the arrays a real run holds at
  its peak; when `gradient` gains an array, add it to both. `gradient` frees the replay before
  making the gradient, so the output never adds to the peak. An inversion
  (`Plan::inversion_memory`, `memory --invert`, checked by `invert`) adds every shot's
  observed traces, three models, the sums over the shots, and per unknown $16m + 49$ bytes
  for L-BFGS memory $m$ (40 until 2026-12-22: a search's direction, trial and bound flags
  are now held through its first trial's gradient run);
  `counts_what_an_inversion_allocates` compares it with
  `Inversion::memory_bytes`, measured the same way. Keep `Inversion::new` from holding a
  solver while it evaluates (it drops its set-up run).

- **A research brief** (another agent's literature review and von Neumann analysis,
  2026-11-20) was checked: its numbers reproduce (`docs/analysis/time_dispersion.py`), the
  transform and the stencil-matched interpolation came from it, and the log's entry lists
  what remains, in its open questions. Its references came from memory: check any on
  Crossref before citing it.

- **Compute:** compile in the dev container; running what it builds on the host is fine (the
  maintainer wants the extra cores), e.g. the web app in a browser on the host.

- **Next:** elastic FWI; the README's roadmap lists the steps.
