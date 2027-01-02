# vibe-rations, for coding agents

A 3D elastic wave simulator (staggered-grid velocity–stress finite differences, eighth order
in space by default, CPML, free surface), built as the forward engine for elastic full
waveform inversion (FWI) and as the basis of a paper. The [README](README.md) explains the
numerics and how they are verified; [docs/research-log.md](docs/research-log.md) records the
experiments; this file is what an agent needs to work on it, and the notes in
[docs/notes](docs/notes) record why things are the way they are.

## Commands

Everything is built in the dev container; nothing is installed on the host (the page's
Node tests are the one exception: `docs/notes/page.md`, "The page's tests"). From the host,
`just in <recipe>` runs a recipe in the container (starting it if need be); `just dev`
opens a shell there instead.

| Command | Does | Time |
|---|---|---|
| `just unit` | Module unit tests, the CLI tests and the examples check | seconds |
| `just physics` | Whole simulations against analytic answers, misfits printed | ~3 min |
| `just test` | Every test, and the checks of the studies that have some (the studies themselves run only by name) | ~3 min |
| `just accuracy [name]` | The stencil order and time step study, Lamb's problem on finer grids, and the free surface's excess by frequency and depth (prints tables) | ~11 min |
| `just interfaces` | The interface study: plane waves at a planar interface, by its position between nodes, the layers' sampling and the order | ~3 min |
| `just staircase [name]` | The staircase study: dipping interfaces, the Hessian study's disk and Marmousi2 at the nodes, by MLAA, by cell shares and band-limited, against finer grids (`STAIRCASE_CONTRAST`, `STAIRCASE_DIPS` for some cases; runs kept in `out/staircase/runs`) | ~3.5 h |
| `just verification [name]` | The report's verification studies: closed forms, convergence in space and time, dispersion, stability, energy, the layers (tables into `out/report/<study>/`; `just report-run verification` makes the report's data) | ~1 h, most under 5 min each |
| `just study [name]` | The inversion study: misfits, stages and preconditioning on small surveys | ~30 min |
| `just drift` | How far the rebuilt forward wavefield drifts, from the band (`gradient --reconstruct`) and inside a surface (`--surface`) | ~20 min |
| `just gradient-accuracy [name]` | The solver's gradients against the exact kernels of a homogeneous full space | ~40 min |
| `just hessian-disk <name>` | What the Hessian adds on a 2D disk: L-BFGS against truncated Gauss–Newton and Newton, Hessian columns, shots on all sides or the top, into `out/hessian-disk` | minutes to hours a case |
| `just hessian-probe <name>` | Newton's steps after 200 of L-BFGS's on the same disk, against more L-BFGS at the same work: does ρ's cross-talk come apart? Into `out/hessian-probe` | hours a case |
| `just hessian-contrast <name>` | L-BFGS against truncated Gauss–Newton and full Newton at equal work on two fast disks that scatter waves back and forth (after Métivier et al.'s foundations), and how far their data are from linear, into `out/hessian-contrast` | minutes to hours a case |
| `just hessian-posterior <name>` | Error bars and cross-talk on the same disk from a low-rank Hessian: the linearised posterior at the start and at L-BFGS's model, into `out/hessian-posterior` | hours a case |
| `just posterior-calibration <name>` | Whether those error bars cover the errors they claim to: truths drawn from the prior, seeded noise, the posterior's mean, its errors against the bars, into `out/posterior-calibration` | an hour for the top survey's first case (eight on gauss for the one with sources on every side), minutes a draw after |
| `just hessian-matrix <name>` | One case of the Hessian matrix along a column (the SEG 2018 poster's survey and its trials), into `out/hessian-matrix` | seconds to minutes (3D: 46 min) |
| `just transmission <name>` | Transmission against reflection on the same disk: surface, VSP and crosswell surveys, inverted, with their Hessians' blocks and posteriors, into `out/transmission` | minutes to hours a case |
| `just surveys <name>` | The same disk under every survey, a free surface and water (`seabed`) among them: L-BFGS (in vp, vs and ρ, the impedances or the Lamé parameters), blocks in all three, posteriors, noisy data, into `out/surveys` | minutes to hours a case |
| `just loh1-seabed <name>` | LOH.1's 2D section under 1 km or 225 m of water, sources in it and receivers on the seabed: the posterior at the true model, into `out/loh1-seabed` | hours a case |
| `just long-offset-posterior <name>` | What long offsets add to the Hessian: Marmousi2's long-offset survey in 2D at the true model, offsets within 4.5 km against all, the blocks at nine points, the low-rank posterior over the section and the exact one at the points by deflated CG, in units any number of processes and machines take (`products`, `assemble`, `lowrank`, `cg`), into `out/long-offset-posterior` (needs `just marmousi2`) | a product a minute on a GTX 1080: days for the whole |
| `just lint` | The pinned versions agreeing across files, the rustfmt check, and clippy with `-D warnings` | |
| `just ci` | `lint` then `test`: what must pass before every commit | |
| `just fmt` | Format the code | |
| `just plan <config>` | Plan a simulation without setting it up: time step, accuracy, warnings, the memory of each way to run it, its disk (`--json`: `memory::Preview`) | instant |
| `just check <config>` / `just run <config>` | Set up / run a simulation | |
| `just memory <config>` | The memory a run needs, part by part, without building it (`--gradient`, `--invert`: those runs') | instant |
| `just release <version>` | On the host, from `main` as it is on GitHub: set the version, tag it with the notes, push; the Publish workflow then publishes both images under it and makes the GitHub release | |
| `just remote-up <host>` / `just tunnel <host>` | On the host: start `vibe-rations serve` on a remote machine (Docker), and forward port 8089 to it | |
| `just gradient <config> <observed>` | Misfit gradient for vp, vs, ρ against observed traces (`--reconstruct`: rebuild the forward field backwards; `--surface`: inside a surface, approximately) | |
| `just invert <config>` | L-BFGS inversion as the configuration's `[inversion]` says | |
| `just gathers <manifest> --out <dir>` | Ocean-bottom receiver gathers (SEG-Y) to an inversion's shots by reciprocity, as the manifest says (README, "Ocean-bottom data") | seconds |
| `just marmousi2` | Fetch Marmousi2 (467 MB, once) and make its model files, for `examples/marmousi2*` | ~2 min |
| `just go-3d-obs` | Fetch GO_3D_OBS's 2D samples (842 MB, once; CC BY-NC-SA, never committed) and make its central inline's model files, for `examples/go_3d_obs` | ~3 min |
| `just marmousi2-bench` | Time forward and gradient runs on it at orders 4 and 8, with their memory | ~10 min |
| `just mac-test <test>` | Build an integration test or a study for macOS into `out/mac/<test>`; run it on the host from the repository (`out/mac/marmousi2_study west_l2 --ignored --exact --nocapture --test-threads 1`). Not `cli`, `examples` or `remote` | ~30 s |
| `just web` | Build the web app (both WebAssembly variants) into `web/dist` | ~1 min cold |
| `just web-test` / `just web-e2e` | Where Node 22 or later (and Playwright) are, not in the dev container: the page's unit tests / those and the built page in headless Chromium (the `web-app` skill) | seconds / about 1.5 min |
| `just web-check` | Where Node and TypeScript are: tsc over the page's files marked `// @ts-check`, protocol.js's messages among them (`web/jsconfig.json`) | seconds |
| `just mac` | Cross-compile the command line for macOS on Apple silicon into `out/mac/vibe-rations`, to run on the host | ~1 min cold |
| `just serve` | On the host: serve `web/dist` at http://localhost:8088 like production | |
| `just report` | Build the solver report's PDF (`report/build/vibe-rations-report.pdf`) from its experiments' committed data | ~20 s |
| `just report-status` / `just report-run [names]` | The report's experiments and whether their data are current / rerun them (the quick ones by default) and record their provenance | |

## Skills

Task guides in `.claude/skills/*/SKILL.md`; any agent can read them:

| Skill | When |
|---|---|
| `dev-container` | Running cargo, just or the simulator; container trouble |
| `run-simulation` | Writing a configuration, sizing a grid, reading the outputs |
| `verify-solver` | Changing the solver, layers, free surface, sources or receivers; adding a physics test |
| `debug-instability` | A run blows up or doesn't drain |
| `conventional-commit` | Committing work |
| `fwi-literature` | Looking up the theory: adjoints, kernels, misfits, PML, free surface; citing it |
| `web-app` | Changing, building, testing or deploying the browser front end |
| `remote-runs` | Runs on another machine: `serve`, `run --remote`, the page's server mode, the solver image |

## Map

```
src/
  main.rs        the CLI: run [--remote | --shots | --gpu[=cuda|opencl] | --slabs N] [--fma] | plan | check | memory | gradient [--gpu] | invert [--gpu [--cpu]] [--worker CMD] | worker [--gpu] | extrude | gathers | serve | remote; gpus (hidden: how serve asks a driver); before any of them, [--threads N] [--flush-subnormals]
  cli.rs         its arguments (clap's Cli), in the library so the page's commands are
                 checked against the real parser
  adjoint.rs     the adjoint run: residuals back through the forward solver, reversed; in a
                 medium that attenuates it keeps what its relaxations make of its strain
                 (`Adjoint::keeping`)
  attenuation.rs a visco-elastic medium's relaxation mechanisms: their frequencies, weights
                 as a cubic in 1/Q, the unrelaxed moduli, the step's coefficients, the
                 frequency a step's moduli are those of; how the unrelaxed moduli and 1/Q
                 move with the model's speeds (`sensitivity`, `curvature`) and with its
                 own 1/Qp and 1/Qs (`loss_sensitivity`), and their second derivatives
                 (`loss_curvature`)
  born.rs        the Born run beside the forward one: the traces' change for a model change,
                 J δm; with Q, from what the forward step's relaxations made, and for a
                 change of 1/Qp and 1/Qs too
  gradient.rs    misfit gradients for ρ, λ, μ (and vp, vs): checkpointed replay or the field
                 rebuilt backwards from the band or inside a surface (Strategy), correlations;
                 with Q, against the adjoint run's relaxed strain, with sums for 1/Q and the
                 chain rule through the unrelaxed moduli (`relaxed_to_nodes`), and the
                 gradient for 1/Qp and 1/Qs from those sums (`losses_to_nodes`)
  inversion/     preconditioned L-BFGS over shots, a module each: mod.rs the optimiser
                 (Inversion: stages, iterations, truncated Newton steps on Hessian products,
                 `newton_iterate`, outputs); unknowns.rs what the unknowns are (relative
                 changes, the parametrisations, bounds and the projection onto them, the
                 change of 1/Q itself, `project_losses`); precondition.rs what directions are
                 multiplied by (illumination, the receivers' side, the Gauss–Newton diagonal,
                 factors, the taper); runner.rs where the shots' runs step and what they
                 cost (Compute, Placement, the misfit, gradient and Hessian's products summed
                 over shots); search.rs L-BFGS, the line search and truncated CG
  shots.rs       an inversion's shots spread over workers (the CPU, a GPU, `vibe-rations worker`
                 processes over ssh), each taking the next shot when free, summed in shot order
  maths.rs       exp, sin, cos, ln and the rest from the pure-Rust `libm`, the same bits on every
                 machine
  medium.rs      whether a medium attenuates, decided once where a run is set up (Medium:
                 what a run holds for an elastic medium or for one that attenuates;
                 Attenuating, `Solver::medium`), so that no two parts can disagree
  misfit.rs      misfits and their exact derivatives: L2, time shifts, phase, envelopes,
                 optimal transport along time, AWI's matching filters; zero-phase low-pass,
                 mutes and windows
  noise.rs       seeded noise for synthetic data: Gaussian, white or band-limited, its rms a
                 level times each component's own, one stream per shot, component and receiver
  parametrisation.rs  vp, vs and ρ and the impedances or the Lamé parameters, each from the
                 other, with first and second derivatives: the inversion's other unknowns
  fft.rs         a radix-2 FFT (twiddles from `crate::maths`): the Hilbert transform,
                 correlations and convolutions the misfits take
  config.rs      the TOML configuration (serde, deny_unknown_fields); default_courant
  grid.rs        the grid and its halo (as wide as the stencil), indexing; one node across
                 y makes it 2D
  hessian.rs     the Hessian's products H δm, second-order terms included: Born and two adjoint
                 runs, replayed from checkpoints; and its entries between chosen nodes, part
                 by part, from one Born run per column (`hessian_block`)
  memory.rs      a run planned from its configuration alone, without building it (preview):
                 time step, warnings, the memory of each way of running it (on the GPU too),
                 the disk it fills
  model.rs       vp, vs, rho on the nodes, and 1/Q where the model attenuates (qp, qs):
                 layers, .npy files (on disk or in memory), spheres
  solver.rs      fields, staggered material, the update kernels (bands of rows marching up),
                 free surface, PointOp; the stress update of a medium that attenuates
                 (Relaxation) and its mechanisms' memory
  simd.rs        which compiled update loops run: AVX2 chosen at run time, or the plain ones
                 (`VIBE_RATIONS_SIMD=off`), or the fused ones when asked (`run --fma`,
                 `VIBE_RATIONS_SIMD=fma`); the loops' Arithmetic (Separate, Fused); an
                 x86-64 CPU's subnormal numbers flushed to zero when asked
                 (`--flush-subnormals`, Subnormals)
  cuda.rs        the time step on a GPU (`run --gpu`): a solver's state on a Device, stepped
                 by cuda/kernels.cu (one source for CUDA C and OpenCL C, compiled at run
                 time); cuda/replay.rs the gradient there, replayed from checkpoints or
                 rebuilt from the band (`gradient --gpu [--reconstruct]`, `invert --gpu`);
                 cuda/hessian.rs the Born run, the Hessian's products and
                 its entries between nodes there; cuda/driver.rs finds NVIDIA's driver and NVRTC with the
                 system's loader, cuda/opencl.rs any GPU's OpenCL driver, cuda/host.rs and
                 host.c run
                 the same kernels on a CPU for the tests
  fd.rs          the staggered Stencil (Taylor or optimised, order 2–16), a row at a time
  cpml.rs        CPML profiles and memory slabs, the sponge factors
  source.rs      wavelets, moment tensors, how sources enter the grid
  surface.rs     a closed surface one node wide: the field recorded on it, injected to rebuild
                 it inside (Aaker et al. 2020; `gradient --surface`, for comparison)
  tdt.rs         the time-dispersion transform: pre-warped sources, un-warped traces
  receiver.rs    recording traces through PointOps
  replay.rs      what a gradient run and a Hessian product do forward and back, on the CPU
                 or a GPU: checkpoints, segments replayed, and the order of a step back
                 (`gradient_step`, `product_step`), whose operations each backend supplies
  section.rs     model files from 2D SEG-Y or Seismic Unix sections: cell averages (Q's by
                 compliance), smoothing, extrusion along y
  segy.rs        SEG-Y read and written: rev 0 and 1, either byte order, IBM and IEEE floats
                 and integers, the trace headers a survey needs (positions, scalars, units);
                 Seismic Unix files (`parse_su`: traces alone, the byte order found by walking
                 their lengths)
  gathers.rs     ocean-bottom receiver gathers to an inversion's shots by reciprocity
                 (`vibe-rations gathers`): the manifest, the OBS and shots placed on the line
                 (Vincenty's geodesic), the traces resampled to the run's times (a sinc under a
                 Kaiser window), `p.npy`, `time.npy` and `live.npy` a gather
  server.rs      `vibe-rations serve`: runs kept for clients that come and go (and forgotten
                 when nobody asks about them), an HTTP API; plans of what it is sent (POST
                 /api/plan: TOML, or a form with model files); the machine (GET /api/info);
                 that it is a run server (GET /mode.json, whatever the page's files hold);
                 server/guard.rs the requests it answers: addressed to a name it is reached
                 by (Host), and changes from its own page or none (Origin); server/http.rs
                 what it answers with and how that is sent, a request's target and query
                 read; server/status.rs a run as its clients see it (Status, Kind, Phase)
                 and when one nobody asks about is forgotten; server/form.rs a plan's body
                 read, text or a form; server/pictures.rs a run's sections, model, volume
                 and traces as pictures or values
  machine.rs     what the machine is, for a run server's clients: its CPU, cores, threads,
                 memory and kernels (Machine), its GPUs as CUDA and OpenCL list them
                 (GpuSearch: each driver asked once, in a process of its own, `vibe-rations
                 gpus`, from a thread of its own; CUDA's free memory again when a minute
                 old), how fast its finished runs went (Speeds of Ran, in speeds.json);
                 nothing that names it or anyone on it
  remote.rs      its client: submit, follow, fetch; an SSH tunnel through the system's ssh;
                 the server's machine in words (describe, `remote … info`)
  view.rs        sections, gathers and |v|'s volume of a live run, and an inversion of
                 synthetic data stepped a unit at a time with pictures of it (the browser and
                 the server share it)
  snapshot.rs    sections and volumes during a run
  simulation.rs  a run set up from a configuration; outputs
  slabs.rs       a run split along x into slabs, a solver each, their halos swapped between
                 the half steps (`run --slabs`; a prototype of splitting a model over machines)
  speed.rs       how fast a run went (Speed: its stepping's time and Mcell/s, as a machine
                 profile counts them), which run.json, gradient.json and inversion.json
                 record (a gradient as gradient_runs forward runs); no clock in
                 WebAssembly; a gradient's time in forward runs', which the planner shares
  image.rs, npy.rs
web/
  src/lib.rs     wasm-bindgen wrappers (Simulator, Inverter) over View and InversionView,
                 and (Planned, Planning) over planned.rs's
  src/planned.rs a run planned before it is set up (Planned): the info, the model under a
                 plane and the traces before the first step, as a set-up's View gives
                 them, from the configuration, its plan and the model files the page
                 holds; native tests hold it to a set-up's bit for bit
  src/settings/  the TOML read and edited for the page, a module each with its native
                 tests: form.rs (the form's settings and edits, toml_edit; a source's
                 mechanism switched whole, the size kept; what an [attenuation] left out
                 takes; why a text doesn't read and where, as the editor counts:
                 config_error), commands.rs (the commands that run it elsewhere: here, a
                 Mac, the dev container, a run server, SSH and tmux, on the CPU or a GPU
                 through CUDA or OpenCL; checked against cli::Cli), transforms.rs (an
                 inversion's start and truth, a configuration in 2D and back),
                 profiles.rs (machine profiles: a run server's own from its `/api/info`,
                 server_profiles; a run's speed imported from its file, imported_speed),
                 estimate.rs (how long a run takes on each), bundle.rs (a run to take
                 away, a store-only zip)
  www/           the page: index.html, app.js (wiring), worker.js (the solver here),
                 files.js (model files, the visitor's or fetched once each),
                 remote.js (the server's solver, same messages; a configuration planned
                 on the page until Run makes its run there), protocol.js (those
                 messages' types, JSDoc), config.js (settings on the page's thread),
                 form.js (the Settings tab, the FWI tab's fields), help.js (a field's ⓘ
                 help, a disclosure), editor.js (the configuration's editor: Copy link, a
                 link's configuration opened, why the text doesn't read and Show),
                 share.js (a configuration in the page's address: raw DEFLATE,
                 base64url, a bound),
                 accuracy.js (how well the grid samples the waves: the Plan and Settings
                 tabs' one rule), plan.js (the Plan tab), fwi.js, plot.js,
                 field-view.js (sections
                 coloured from the solver's values, WebGL2 or the CPU; the 3D view's box),
                 box.js (the box's camera, projection, axes and picking), model-view.js
                 (the model under a section as a picture, its interfaces outlined),
                 energy.js (the largest velocity over the run, and whether it grows),
                 export.js (the picture with its title, scales and key, for a PNG or a
                 WebM of the replay),
                 gather.js (the gather drawn from the traces), replay.js (the run's
                 sections, to go back through), theme.js (light or dark before the page
                 paints), util.js, style.css
  build.sh       builds web/dist: single-threaded and threaded WebAssembly, page, examples,
                 mode.json (no run server: a static host's answer to the page)
  sws.toml       static-web-server settings, with the cross-origin isolation headers
  e2e/           the built page in headless Chromium (Playwright, node:test), serve.mjs,
                 a static server with sws.toml's headers, and speeds.mjs, the solver's
                 speed by thread count; fixtures/ its configurations, and runs' files to
                 import (speeds/: the solver's, an older version's, one cut short)
  test/          Node unit tests of the page's helpers and of the wasm's wrappers
  Containerfile  the hosted page's image
Containerfile    the solver's image: `vibe-rations serve` with the page, for remote machines;
                 its `marmousi2` and `page` stages are web/Containerfile's, instruction for
                 instruction
docs/
  references.bib every work cited anywhere in the repository
  research-log.md experiments, results and decisions, for the paper
  notes/         decisions and lessons the code doesn't show, a file per area (below)
  analysis/      von Neumann analysis (pure Python): dispersion, time-space, time dispersion
report/          the solver report (LaTeX): main.tex, preamble.tex, sections/, and its
                 generator report.py, which runs the experiments of experiments/<section>/
                 (manifests of commands), keeps their reduced results with provenance.json in
                 data/<section>/ (committed), and builds the PDF; README.md: its conventions
deploy/kubernetes/  Deployment, Service, HTTPRoute (Kustomize)
deploy/simulation-host/  setup.sh for a Debian machine that runs simulations, and the record of
                 gauss, the one it was written for
.github/workflows/  ci.yaml (`just ci`; `just web-e2e` when the page or solver changes),
                 publish.yaml (build and push both images; on a tag from `just release`, the
                 GitHub release once both are pushed), report.yaml (the report's PDF as an
                 artifact)
tests/           what `cargo test` runs (`just test`): the solver's tests, a binary each
  physics.rs     whole simulations: analytic solutions, layers, reciprocity, stability
  cli.rs         the binary, run as a process
  remote.rs      the server and client as processes: same results as local, reattach, restart,
                 plans sent as text or a form, refused (400, 413) or large, forgetting,
                 deleting during a stalled upload, a burst of new connections answered at
                 once, a body declared huge and never read, one sent in chunks and never
                 read, a request framed two ways answered once, the machine described naming
                 nobody, GPU drivers that crash or hang leaving it answering, finished
                 runs' speeds kept across a restart, requests for other
                 names or from other sites refused, a running run found near where it got
                 to after the server is killed, mode.json saying it is a server
  examples.rs    every example sets up without warnings
  common/        closed-form solutions and setup helpers the tests and studies share (`planar`:
                 a 3D configuration cut to 2D along y = 0); report.rs: tables, curves and values
                 written for the report where `VIBE_RATIONS_REPORT_DATA` points (else
                 `out/report/<study>/`), which `physics.rs` uses too; stokes.rs: a point force's
                 field with its gradient for any time function, and the exact kernels; plane.rs:
                 plane waves at normal incidence on an interface, kept exactly 1D, and their
                 exact answer; lamb.rs: Pekeris's closed form for a vertical force on the
                 surface of a Poisson solid, and the survey that tests it; line.rs: the 2D line
                 explosion and line force; explosion.rs: an explosion's pressure and a point
                 scatterer's Born pressure, as the grid spreads a node's change;
                 attenuating.rs: the explosion, the point force and plane waves in a medium
                 that attenuates, at each frequency with the stepped mechanisms' complex
                 speeds, and the sums over frequency that make traces of them
studies/         the studies: ignored tests that run experiments when asked by name, from the
                 root (`cargo test --release --test <study> <case> -- --ignored`, or a `just`
                 recipe), each a test target in Cargo.toml; `cargo test` builds only those
                 with checks of their own (`test = true`: analytic_inversion,
                 gradient_accuracy, hessian_posterior, long_offset_posterior,
                 marmousi2_study, posterior_calibration, staircase)
  accuracy.rs    the stencil-order study, Lamb's problem on finer grids, the free surface's
                 excess by frequency and depth, and the Born run and the Hessian against
                 Lamb's problem (ignored; `just accuracy`; the last is the report's
                 experiment `verification/lamb-hessian`)
  interfaces.rs  plane waves at a planar interface, by position, sampling and order (ignored;
                 `just interfaces`)
  staircase.rs   dipping interfaces, a disk and Marmousi2's section put on the nodes at the
                 nodes, by MLAA (`staircase/mlaa.rs`, after the maintainer's 2018 code), by cell
                 shares and band-limited, against finer grids (ignored; `just staircase`)
  inversion_study.rs  misfits, stages and preconditioning on small surveys (ignored; `just study`)
  marmousi2_study.rs  inverting Marmousi2's central and western parts: misfits, mutes, the
                 slow-wave phase check, layer stripping, the true top, and the whole section's
                 long-offset survey (`examples/marmousi2/long-offset*.toml`) and its remedies
                 for cycle skipping scored by part, the same cut to 2D to screen them
                 (`long_offset_2d`), Petrov & Newman's (2017) offset ladder with time
                 damping on it (`long_offset_2d_ladder`), and a start from first-arrival
                 traveltime tomography
                 (`marmousi2_study/tomography.rs`: fast-sweeping eikonal, rays, smoothed
                 Gauss–Newton) (ignored; `just marmousi2-study <name>`; needs `just
                 marmousi2`)
  reconstruction.rs  the rebuilt wavefield's drift, from the band and inside a surface
                 (ignored; `just drift`)
  gradient_accuracy.rs  gradients against the exact kernels (studies ignored; `just
                 gradient-accuracy`; `by_grid_spacing` is the report's experiment
                 `verification/kernels`), and a baseline at the coarsest grid
  verification.rs  the report's verification studies, one test per experiment of
                 `report/experiments/verification/`: closed forms in 3D and 2D, Lamb's problem
                 and a planar interface by grid, convergence in space and time, dispersion
                 against the von Neumann relation, the stability limit, energy in a closed
                 box, the layers by width (ignored; `just verification [name]`)
  hessian_study.rs  the Hessian probed on the sphere survey: point-spread functions from
                 differences of the gradient, the Gauss–Newton diagonal from random probes
                 (ignored); and `hessian_study/disk_probe.rs`, truncated Newton after 200
                 iterations of L-BFGS on `hessian_disk`'s disk against more L-BFGS at the same
                 work (ignored; `just hessian-probe <name>`), kept out of `hessian_disk.rs` so
                 the report's disk experiments stay current; `hessian_study/loh1_shots.rs`,
                 `loh1_posterior`'s error bars with a denser line of shots (`LOH1_SHOTS`;
                 ignored), kept out of `loh1_posterior.rs` for the same reason; and
                 `hessian_study/contrast.rs`, the same comparison on two disks faster by half
                 or twice as fast, after Métivier et al.'s foundations, with the Born error and
                 the curvature along the true update that say how far their data are from
                 linear (ignored; `just hessian-contrast <name>`)
  hessian_matrix.rs  the Hessian matrix along a column under the source, after the SEG 2018
                 poster: exact blocks against closed forms, the misfit's own curvature, and
                 trials of what is numerical (ignored; `just hessian-matrix <name>`); the
                 report's experiment `hessian/between-nodes` runs some of them (`trials_report`),
                 writing where `VIBE_RATIONS_REPORT_RAW` points, and `hessian/born-closed-form`
                 its 3D case `coarse` again, for the Born traces
  hessian_disk.rs  what the Hessian adds on a disk: L-BFGS against truncated Gauss–Newton and
                 full Newton (`Inversion::newton_iterate`), Hessian columns and parameter
                 coupling, shots on all four sides or the top alone (ignored; `just hessian-disk`);
                 `hessian_study/transmission.rs` (a module of `hessian_study`, so that the
                 report's disk experiments stay current) puts the same disk between wells:
                 surface, VSP and crosswell surveys (ignored; `just transmission <name>`);
                 `hessian_study/surveys.rs` adds a free surface over the top survey and an
                 ocean-bottom survey under 255 m of water, blocks in three parametrisations,
                 inversions in each and noisy data (ignored; `just surveys <name>`), and
                 `hessian_study/loh1_seabed.rs` puts `loh1_posterior`'s section under water
                 (ignored; `just loh1-seabed <name>`)
  hessian_posterior.rs  error bars and cross-talk on the same disk: the linearised posterior
                 from a randomised low-rank Gauss–Newton Hessian (Nyström) under a smooth
                 prior, at the start and at L-BFGS's model (ignored; `just hessian-posterior`);
                 `POSTERIOR_DEVICE=cuda` steps its runs on the GPU
  loh1_posterior.rs  the same posterior on a 2D section of LOH.1 with a free surface and a
                 surface survey, at the true model, by depth (ignored; `just loh1-posterior`)
  local_posterior.rs  the same, over a window and a halo around it only, against the whole
                 section's: what a local estimate on Marmousi2 or Gullfaks must let vary
                 (ignored; `just local-posterior`)
  section_posterior.rs  the window's posterior where the whole is out of reach: 2D sections
                 of Marmousi2 and Gullfaks at the true model, fluids held (ignored; `just
                 section-posterior <case>`)
  long_offset_posterior.rs  what long offsets add to the Hessian: the long-offset Marmousi2
                 survey cut to 2D at the true model, its offsets within 4.5 km against all of
                 them: the Gauss–Newton blocks at nine points, the posterior over the section
                 from a Nyström approximation, and the posterior at the points exactly by
                 conjugate gradients it preconditions, bounded from below (Gauss) and above
                 (Gauss–Radau) at every step; its work in units claimed across processes and
                 machines (ignored; `just long-offset-posterior <name>`)
  posterior/     what those share: the prior, the Nyström approximation, the solves
  shared/        helpers a new study takes (where it writes, a noise level's name, a map on a
                 section's nodes), kept out of `posterior/` and `tests/common`, which
                 experiments depend on whole; older studies keep their copies until their
                 experiment is rerun
  posterior_calibration.rs  whether those error bars cover the errors they claim to: truths
                 drawn from the prior, seeded noise, the posterior's mean by L-BFGS, its
                 errors along the start's eigenvectors and at the nodes, by noise level, with
                 data from the inversion's grid or one of half its spacing, and against the
                 posterior linearised at each draw's mean (ignored; `just
                 posterior-calibration <case>`)
  analytic_inversion.rs  the inversion against Born's Gauss–Newton solution in a full space:
                 J from Stokes's solution, checked against the kernels; studies ignored;
                 `analytic_inversion/attenuating.rs`, a module of it, is the same survey in
                 a medium that attenuates, its quality factors held: J from the Green's
                 tensor at complex speeds, a frequency at a time, and in `lossless` the
                 medium without loss on the same operator (ignored; `cargo test --release
                 --test analytic_inversion attenuating:: -- --ignored --skip lossless --skip
                 quality`; the report's experiments `attenuation/born-inversion` and
                 `born-inversion-elastic`)
  analytic_quality.rs  a module of that module (`attenuating::quality`), kept outside its
                 directory: the same survey with the speeds held and 1/Qp and 1/Qs the
                 unknowns, Born's sensitivity for them from the medium's own complex moduli,
                 the solver's gradient against it, Gauss–Newton by damping and the inversion
                 as it runs (ignored; `cargo test --release --test analytic_inversion
                 attenuating::quality:: -- --ignored`; the report's experiment
                 `attenuation/born-quality`)
  report_wavefields.rs  the four wavefields of one Hessian product in 2D (forward, Born,
                 adjoint, second adjoint split into its Gauss–Newton and second-order parts),
                 for the report's theory section (ignored; the experiment `theory/wavefields`)
  report_contributions.rs  the same survey with eight shots: the gradient, both parts of the
                 Hessian's product for a change inside the disc and at its mirror image, and
                 one step each from L-BFGS, Gauss–Newton and full Newton (ignored; the
                 experiment `theory/contributions`)
  report_numerics.rs  what the report's "Numerical method" section quotes about the scheme:
                 coefficients, stability limits, dispersion curves, defaults, read from the
                 code with no simulation (ignored; the experiment `numerics/stencils`)
  report_attenuation.rs  a full space and plane waves in a medium that attenuates against
                 their closed forms, as `physics.rs` tests them, with traces, misfits and the
                 measured Q and phase speed by frequency for the report's section on
                 attenuation (ignored; the experiments `attenuation/full-space` and
                 `attenuation/plane-waves`)
examples/        annotated configurations; the marmousi2 ones need `just marmousi2`'s model
                 files, and loh1's reference solution comes from `examples/loh1/fetch.sh`,
                 SW4, a second code to run it, from `examples/loh1/sw4.sh`, and Axitra,
                 a second reference, from `examples/loh1/axitra.sh`; loh3 is LOH.1 with
                 attenuation, its reference from `examples/loh3/fetch.sh`, a second one
                 from Axitra too, and `examples/loh3/compare.py` sets a run beside both;
                 go_3d_obs's need `just go-3d-obs`'s (an ocean-bottom line through
                 GO_3D_OBS, whose files are CC BY-NC-SA and never committed);
                 marmousi-l2 and overthrust-l2 are the plain L2 baselines of Alfarhan et al.
                 (2026), acoustic, whose model files their own scripts make (overthrust-l2's
                 `fetch.sh` downloads the model, 531 MB); overthrust-elastic replicates
                 Brossier et al.'s (2009) elastic long-offset inversion of the same model,
                 its scripts making the model files, the damped start from the observed
                 first breaks (`first_breaks.py`, `make_configs.py --line`) and the scores
vendor/tiny_http/  the server's HTTP library, 0.12.4 with a body sent in chunks and left
                 unread read to its end however long (upstream stops at 256 KiB and closes),
                 taken in crates.io's place (`[patch.crates-io]`) and kept out of the
                 workspace; VENDORED.md says where it is from, what differs, and what
                 0.12.1 to 0.12.4 brought in place of the fixes it carried
```

## Conventions

- **Commits:** conventional commits (`feat:`, `fix:`, `test:`, `docs:`, `build:`,
  `refactor:`, `perf:`, `chore:`), unsigned (`git commit --no-gpg-sign`: signing is on in
  the maintainer's global config), one logical change each, and `just ci` green before each.
  Commit as you go, on a branch rather than `main`. The `conventional-commit` skill has the
  details.
- **Citations:** every work cited anywhere (code, docs, commits, skills) gets an entry in
  `docs/references.bib`, checked against the paper or its Crossref record, with a `note` for
  anything unchecked. Prose cites by author and year; the research log by key, `[@key]`.
- **Research log:** every experiment that informs a decision goes in
  `docs/research-log.md`: question, method, results (with numbers), decision, and how to
  reproduce it. That is the raw material for the paper.
- **Math** in Markdown is LaTeX: `$…$` inline, `$$…$$` displayed. Code comments may use
  Unicode, since rustdoc doesn't render LaTeX.
- **Tests:** unit tests sit next to the code in `#[cfg(test)] mod tests`; anything that runs a
  whole simulation goes in `tests/physics.rs`. A study, an experiment run when asked, goes in
  `studies/` as ignored tests, with a `[[test]]` entry in `Cargo.toml` (`test = false` unless
  its file has checks for `cargo test`). New behaviour gets a test. Don't loosen a physics
  tolerance to make a change pass. When a deliberate change trades one baseline for another,
  record both numbers in the test's doc comment, in `docs/notes/baselines.md` and in the log.
- SI units; $z$ points down; arrays are $x$-fastest, padded by `grid.halo` nodes.
- Comments say why, not what. Doc comments on public items.

## Standing invariants

What every change must keep, whatever its area. Each comes from a note in `docs/notes/`,
which says why and what it cost to learn.

- **A refactor or a speed-up changes no bit.** Every `just physics` line and every output
  file of the command line stays what it was, unless the change says why. Don't loosen a
  physics tolerance to make a change pass; the baselines are in `docs/notes/baselines.md`
  (fail if worse, update if better).
- **The GPU's kernels are the CPU's operations in the CPU's order** (`src/cuda/kernels.cu`,
  compiled without fused multiply-adds). When the update loops, the layers, the mirrors,
  the sponge, the step's order, the correlations, the Born run's sources, the Hessian's
  terms or the relaxations change, the kernels and `src/cuda/*.rs` follow, operation for
  operation; the `…_bit_for_bit` tests catch a miss without a GPU, and through PoCL the
  OpenCL build's (`docs/notes/gpu.md`, `docs/notes/attenuation.md`).
- **The elastic branches keep their operations** where a medium that attenuates adds its
  own. The medium is decided once (`crate::medium::Medium`, `Solver::medium`), and code for
  one kind never runs for the other. Run the elastic twin of every test with $Q$, and the
  suite with `--no-fail-fast` (`docs/notes/attenuation.md`).
- **Sources are the transpose of receivers** (`Solver::field_weights`, `PointOp`); adjoint
  FWI depends on it, and the reciprocity and dot-product tests check it.
- **Gradients are those of the discrete run**, and an operation added to the step must be
  undone in reverse order by `Solver::step_back_with` (`docs/notes/gradients.md`).
- **Memory is counted before it is allocated, exactly.** A run that gains a large array
  adds it to `memory::Plan` and to the run's `memory_bytes`; the tests compare the plan with
  what runs hold, and `tests/memory.rs` counts every allocation (`docs/notes/project.md`).
  **Count bytes in 64 bits**: the page's WebAssembly is 32-bit and wraps silently.
- **Transcendental functions come from `crate::maths`** (`libm`), so that every machine
  gives the same bits; `sqrt` and `powi` stay std's (`docs/notes/inversion.md`, "Shots spread
  over workers and machines").
- **The plain and AVX2 update loops never fuse a product into a sum**, and everything they
  call is `#[inline(always)]`; fused arithmetic is a third copy, by request
  (`docs/notes/numerics.md`, "Performance"). A stencil length needs its arm in
  `fd::differences`; time every order before tidying the arms.
- **A 2D grid steps as a 3D slab constant along y, bit for bit**: a new $y$-derivative goes
  under `g.spans(1)`; and when an update gains an $x$-derivative, the slabs' swaps follow
  (`docs/notes/numerics.md`).
- **The run server listens on localhost only**; SSH is its security, and it refuses other
  sites' pages by Host and Origin. Never publish it more widely without authentication
  (`docs/notes/server.md`, "Remote runs").
- **The page plans what a set-up would show, bit for bit** (`web/src/planned.rs`, its native
  tests), and its words and limits follow config.rs by hand: a new `MisfitKind` goes into
  both selects and `MISFITS`, a changed default into its `data-help`
  (`docs/notes/page-forms.md`).
- **The command line's pictures are pinned by pixel hashes**; change them only on purpose,
  with the hashes, in one commit (`docs/notes/page.md`, "Web rendering").
- **Report data follow the code**: commit the code, rerun the experiments it makes stale,
  commit their data; a manifest's title is part of what it is made from
  (`docs/notes/project.md`, `report/README.md`).
- **Subnormal numbers are flushed only by the program's option**, never by a library or the
  environment (`docs/notes/numerics.md`).
- **tiny_http is vendored with a fix**; `just lint` fails if `Cargo.lock` takes it from
  crates.io, and Renovate waits for approval on its releases (`docs/notes/server.md`,
  `vendor/tiny_http/VENDORED.md`).

## Notes

Decisions and lessons the code doesn't show live in `docs/notes/`, a file per area, newest
first within each. A note is cited by its title, here, in skills and in other notes:
`grep -rn '\*\*<title>' docs/notes` finds it. When you learn something the code doesn't
show, add a note to its area's file; put a line in the list above only if every change must
keep it.

| File | What its notes cover |
|---|---|
| [page.md](docs/notes/page.md) | The web page: its look, views and pictures, threads, rendering, and its tests |
| [page-forms.md](docs/notes/page-forms.md) | The page's forms, editor and links, the Plan tab, runs planned on the page |
| [server.md](docs/notes/server.md) | The run server, its client, and the page's runs on it |
| [attenuation.md](docs/notes/attenuation.md) | A medium that attenuates: the forward run, gradients and the Hessian with Q, Q as an unknown |
| [gpu.md](docs/notes/gpu.md) | The step, gradients and the Hessian on a GPU, through CUDA and OpenCL |
| [hessian.md](docs/notes/hessian.md) | The Hessian's products, its matrix between nodes, the posterior's error bars |
| [inversion.md](docs/notes/inversion.md) | L-BFGS, misfits, mutes, preconditioning, shots over workers, Marmousi2, ocean-bottom gathers |
| [gradients.md](docs/notes/gradients.md) | The adjoint run and gradients, the wavefield rebuilt backwards or inside a surface |
| [numerics.md](docs/notes/numerics.md) | Stencils, time dispersion, the free surface, interfaces, sources and receivers, 2D, slabs, speed |
| [baselines.md](docs/notes/baselines.md) | The physics tests' baselines at the default scheme |
| [project.md](docs/notes/project.md) | Machines, memory plans, releases, the report and its studies, LOH.1 |
