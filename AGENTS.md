# vibe-rations, for coding agents

A 3D elastic wave simulator (staggered-grid velocity–stress finite differences, eighth order
in space by default, CPML, free surface), built as the forward engine for elastic full
waveform inversion (FWI) and as the basis of a paper. The [README](README.md) explains the
numerics and how they are verified; [docs/research-log.md](docs/research-log.md) records the
experiments; this file is what an agent needs to work on it, and the notes below record why
things are the way they are.

## Commands

Everything is built in the dev container; nothing is installed on the host (the page's
Node tests are the one exception: Notes, "The page's tests"). From the host,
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
| `just web-test` / `just web-e2e` | Where Node 22 (and Playwright) are, not in the dev container: the page's unit tests / those and the built page in headless Chromium (the `web-app` skill) | seconds / about 1.5 min |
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
                 read, the machine described naming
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
                 gradient_accuracy, hessian_posterior, marmousi2_study,
                 posterior_calibration, staircase)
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
                 (`long_offset_2d`), and a start from first-arrival traveltime tomography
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
                 `fetch.sh` downloads the model, 531 MB)
vendor/tiny_http/  the server's HTTP library, its pool's lost wake-ups fixed and a body left
                 unread read out a few KiB at a time, one sent in chunks too, taken in
                 crates.io's place
                 (`[patch.crates-io]`) and kept out of the workspace; VENDORED.md says where
                 it is from, what differs, and why a fork's fixes for two CVEs are not taken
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
  record both numbers in the test's doc comment, here and in the log.
- **Sources are the transpose of receivers** (`Solver::field_weights`, `PointOp`).
  Adjoint FWI depends on it; the reciprocity and dot-product tests check it.
- SI units; $z$ points down; arrays are $x$-fastest, padded by `grid.halo` nodes.
- Comments say why, not what. Doc comments on public items.

## Notes

Decisions and lessons, newest first. Add to them when you learn something the code
doesn't show.

- **The model before Run is planned on the page** (`web/src/planned.rs`, lib.rs's
  `Planned`, config.js's `planned()`; B3, 2026-12-23). A run's info, the model under a
  plane and its traces before the first step, made from the configuration, its plan and the
  model files the page holds, without building the model or a solver: what a page a run
  server serves needs to show a configuration with nothing set up there. What the code
  doesn't show: (1) **It repeats the set-up, and native tests hold it there bit for bit.**
  What binds it: `View::underlay` (a plane's nodes row by row from the top, across and down
  as `Snapshot::nodes` lays them out); the shade a section has, `snapshot`'s `FASTER_DARKER`
  and `LAYER_SHADE` over the absorbing layers' nodes (`cpml::layer_widths`);
  `Model::fill_sphere`, asked whether a sphere holds a node of a model one node in size
  with the centre moved by the node's place, the same distance to the bit (a row's nodes in
  a sphere are one run, found by bisection); how `Model::from_files` reads model files (the
  whole grid or a section the same at every y, float32 or float64, an `.npy` header of any
  version) and the order it checks a model in, with its words (layers or files; vp, vs,
  each node's quality factors, ρ; the spheres' radii and quality factors; then
  `Model::validate`'s first unphysical node, x fastest); and `RunInfo`, a struct literal
  there, so that a field added to it fails to compile until it is planned. A layered
  model's values come from a column, `Model::from_files` on a grid of 1 × 1 × nz with the
  spheres taken out: no change to model.rs. When any of these changes, `planned::tests`
  fails in `just unit`: every example and fixture of the page's tests, Marmousi2 where
  `just marmousi2` has made its files (seven distinct grids, boundaries and models; the
  `long-offset-1km*` examples name files it doesn't make), cases made to trip it (spheres
  through nodes, nested, off the grid, holding none; files of each shape, kind and header;
  a section's nodes a sphere covers in a depth's first rows and not after), each plane
  against a set-up's `View` (every node along an axis up to 64, else a spread with the
  layers' edges), the traces byte for byte, each refusal in `Simulation::with_files`'s
  words, and seeded fuzzes of 60 layered models and 60 from files, with spheres. (2) **The
  info is the plan's in places.** `memory_bytes` and `memory` are the plan's run's (in 64
  bits: the page's WebAssembly is 32-bit), as a server's set-up records them, and what only
  a set-up knows is absent, not guessed: `kernels`, `setup_seconds`, `subnormals`,
  `device`, a speed, `slabs`. Where spheres hide a layer or another sphere, or an elastic
  sphere's speeds aren't single-precision numbers, the time step and what follows from it
  (`dt`, `dt_stable`, `steps`, `duration`, `samples`, `sample_interval`,
  `first_sample_time`, the memory), `slowest_wave`, `points_per_wavelength`, `band` and the
  warnings are the plan's, as the Plan tab shows them, until Run: the plan counts every
  layer and sphere, those hidden too, and `Model::extremes_in` takes an elastic sphere's vp
  and vs as written where the model holds them in single precision (it narrows layers' and
  lossy spheres'), so a sphere's vs of 1406.7933650702596 is the plan's slowest wave where
  a set-up's is 1406.7933349609375, and `dt` differs in its last bits. The tests name these
  fields as the only ones that may differ, and hold the examples' and fixtures' info whole.
  At Run remote.js's `started` brings the server's info, which app.js shows and takes its
  step total from (`web/e2e/server.test.mjs` runs case b: 65 steps planned, 34 run).
  (3) **What it leaves to the set-up**: a layered model with spheres whose layers alone are
  unphysical. Whether the spheres hide every such node, and which node a set-up would name
  first, only the model built whole can say, so `Planned::new` refuses it as
  `ServerDecides` (words that begin "the server decides: " in WebAssembly; `planned()`'s
  error carries `fallback: "spheres"`); without spheres the column's first bad node is the
  model's, refused in the set-up's words. A model whose files are too large for the page's
  WebAssembly is `fallback: "large"`; a configuration without model files that traps (a
  billion receivers) is refused in the trap's words, as `plan()` refuses it, since nothing
  then is the server's to show (it was set up there, and called too large for its files).
  For either remote.js sets the run up on the server, paused, to show it,
  the one exception to nothing there before Run (the note "The page's runs on the server").
  `planned.rs` fuzzed with 1,200 layered configurations, an unphysical layer one time in
  eight, under the design prototype's harness (not in the repository): no refusal by the
  page alone, none in other words, 265 left to the set-up (which refused 263). (4) **No copy of the files**: `Planned` keeps where each
  file's values start, their kind and the file's length, and `ModelFiles` a number new with
  it and with each file added; `underlay` refuses other files, and config.js makes it again
  when `held()` holds others or after a trap started the WebAssembly afresh. (5) **A plane of
  more than 2^24 nodes (4096 × 4096) has no model under it** (`MOST_NODES`): its four
  arrays would take over 256 MiB at once. app.js's draw path draws a frame with no
  underlay for its plane (no shade, no model, no interfaces): remote.js sends such a plane's
  zero section without one, and the info list says the model under it is drawn once Run
  sets the run up, and, where there are absorbing layers, their band too: the key, drawn
  from the info, still names it ("darker band: absorbing layers", lighter in some maps)
  where the missing shade draws none. (6) **One plan**: `plan()` and
  `planned()` share the last plan of the same text and held files, so the page plans a
  configuration once, and `Planned` takes it as it is; the model is checked before the
  plan, as `Simulation::with_files` does. (7) **Costs**, in WebAssembly under Node on one
  thread of a cloud core, medians of five: the survey and the info 0.6 ms for loh3 and for
  `explosion.toml` (the largest example with spheres), 0.5 ms for a layered 301 × 301 × 201
  grid, 11 ms for Marmousi2 whole from its files with a sphere of 1.6 km, 125 ms for
  1001 × 1001 × 501 nodes with two spheres (a run of 39 GiB); a plane through the middle
  0.2–2.5 ms for those but the last, 11–24 ms there, the heap growing by a plane's four
  arrays (31 MiB for its xy plane). The plan, which the page made before, takes 0.5–2 ms
  but for a band's first optimised coefficients, about half a second. **A section's
  background counts as read at a depth only after a row without spheres**: counted from a
  row a sphere reached, a bad node the sphere covered there and showed further on was
  passed over, and reading every row a sphere reached took Marmousi2 with its sphere
  225 ms. (8) **The survey goes in pieces on the page's thread** (`Planning`, config.js's
  `planned()`, which is async): it reads every node of a whole grid's files, 0.8 s for
  301 × 301 × 301 nodes in Chromium and 4.3 s with the CPU slowed four times, one task
  that held the page. Now a depth at a time until 30 ms have gone (`PIECE_MS`), a turn of
  the page's between (a `MessageChannel`'s message: a nested timer waits 4 ms more), so the
  longest the page waits is 33 ms, 48 ms slowed, for 4% more time in all; a newer load
  gives an older survey up between pieces (remote.js's `abandoned`), and the same text and
  files are surveyed once (`lastSurvey`, by name and bytes, whatever instance holds them:
  shown again or made again after a trap, 0.2 ms). What a survey carries from one depth to
  the next is `Planning`'s (the extremes so far, the spheres taken), and the native tests
  plan every configuration they plan whole a depth or three at a time too, the ranges to
  the bit, the info and the refusals the same (`in_pieces`). The plan that `plan()` makes
  of such files, which the page made before B3 too, is still one task.

- **The posterior's error bars, calibrated** (`studies/posterior_calibration.rs`; the log's
  "Calibrating the Hessian's error bars", 2026-12-23, and "The error bars on the survey lit
  from every side", 2026-12-24). Truths drawn from the prior, seeded noise, the posterior's
  mean, its errors against the bars. What the code doesn't show: (1) **the noise must not
  depend on the truth.** The balanced misfit's noise, η times each component's rms in each
  shot of the observed traces, is another noise for every truth (a vertical force's $v_x$
  along its own line is nearly all the target's scattering), so no posterior made once holds
  it: calibrate with one level fixed before the data and the plain L2 misfit
  (`balance = false`). (2) **Linearise at the posterior's mean where the test along the
  eigenvectors finds the bars narrow, whatever the degrees of freedom.** On the disk's top
  survey the start's bars hold at 30% and 10% noise (23 and 55 degrees of freedom); at 3%
  (105) the errors along the directions the data hold nine tenths of are 1.17 times the
  claimed standard deviation, and at each draw's own mean they are right again. Not because
  the curvature changes (0.88–1.38 of the start's) but because those directions turn a few
  degrees (`start_against_mean`): where the claimed variance is a hundredth of the prior's, a
  component of a few per cent along a direction the data barely hold doubles it. On the
  survey with sources on every side they hold there at 30% and 10% with 184 and 231 degrees
  of freedom, so the count alone doesn't say when. (3) **Judge along the eigenvectors, pooled
  by the data's share**, not node by node: the error fields are smooth, a draw's free region
  holds about 25 independent values, and seven draws' coverage scatters by ±0.1, which hid
  that excess. (4) A 5 m grid's data differ from the 10 m grid's only within 35 m of the
  sources, the force's near field, which the model can't reach: a test of model error needs
  an error that reaches the model. (5) **An approximation short of the data's curvature makes
  the bars too wide in the middle of the spectrum**, as a Nyström approximation is a lower
  bound: on the survey with sources on every side 768 products leave out a trace that, times
  $\sigma^2 c$, bounds the degrees of freedom missed at 71 and 642, and at 10% the directions
  the data hold a tenth to nine tenths of come out at 0.62 and 0.71 of the claimed variance
  (at 30%, a tenth to a half: 0.79), every draw below 1. Quote $\sigma^2 c$ times the
  left-out trace beside a posterior.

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

- **Ocean-bottom receiver gathers by reciprocity** (`vibe-rations gathers`,
  `src/gathers.rs`, `src/segy.rs`; the log's "Ocean-bottom receiver gathers by
  reciprocity", 2026-12-22; README, "Ocean-bottom data"). Paper 3's first step: each OBS a
  source (a hydrophone's gather an explosion, a geophone's a force), every airgun shot a
  receiver of pressure. What the code doesn't show: (1) **a run's pressure at sample m is
  of time $(m r + 1)\Delta t$**, the stresses', though `time.npy` labels it
  $(m r + \tfrac12)\Delta t$ as the velocities', so the reader samples a gather at the label
  plus half a step. A test that writes a run's traces as field data must shift them back
  (its manifest's `shift`: $\Delta t$ for pressure, $\tfrac12\Delta t$ for velocity). (2)
  **The geophone's pair holds wherever the OBS is**, to $3.4 \times 10^{-5}$ across the
  seabed; **the hydrophone's only where the bulk modulus is the same over each explosion's
  nodes**: on a node 20 m into rock to $1.1 \times 10^{-6}$ at the ratio of the moduli,
  5 m above the seabed between nodes 11.6% off after the best scale. So `survey` warns of a
  hydrophone between nodes; a volume-injection source, pressure's own transpose, would end
  it. Comparing velocity with pressure needs an exact half-sample shift: averaging two
  samples gave a $10^{-3}$ error that fell with the step and looked like the scheme's. (3)
  **The resampling's window matters at $10^{-5}$**: a Hann-windowed sinc of 16 samples a
  side changed a 10 Hz Ricker from 2 ms to 0.5 ms by $-3.5 \times 10^{-5}$ in amplitude,
  which the end-to-end test read as a scale of 1.00002 on every trace; Kaiser at
  $\beta = 12$ changes it by $7 \times 10^{-8}$ and passes about 0.76 of the cut-off. Each
  output is divided by its weights' sum over the whole reach (a constant passes exactly);
  past the record's ends the samples are zero. (4) **In the end-to-end test the field's
  records run 0.25 s past the reciprocal run's**: equally long, the kernel was cut short over
  the last 16 samples and the shot arriving there was 5% off. Its runs keep the time error
  (`remove_time_dispersion = false`): in 2D the transform's un-warp spreads a record's end
  over it, and two runs of different lengths then differ by $3$–$5 \times 10^{-4}$ over
  their first 0.8 s and 5–10% at the end. (5) **Not done, and needed before field data**:
  the misfit doesn't read `live.npy` (a gather's missing or dead shots), so L2 fits zeros
  there; no wavelet from the data (a manifest's `wavelet` is a Ricker or a Gaussian); and
  the observed traces of every shot are held, 10.5 GiB for 75 OBS of 2,500 shots, 60 s at
  4 ms. The section reader (`section::read_segy`) now reads through `segy::parse_fixed`, the
  binary header's length for every trace, as it did. (6) **GO_3D_OBS as the stand-in**
  (`just go-3d-obs`, `examples/go_3d_obs/`; README, "Ocean-bottom data"): its 2D samples are
  Seismic Unix files, little-endian, whose speeds and densities are already SI. Its seabed
  is hard (vs/vp 0.43 under the water), so a 50 m node holding a third of water averaged to
  vp 1581, vs 1369 m/s, a negative λ: the water's compliance lowers the P modulus while the
  S modulus is the rock's alone. Such a node (25 on inline 2001 at 50 m) now takes the rock's
  averages alone, only where the mixed ones are unphysical, so Marmousi2's soft seabed and
  its files are as they were. `extrude --qp --qs` averages 1/Q with the compliances as
  weights (the loss of the harmonic mean of the complex moduli to first order, the solver's
  own rule at an interface); its samples never let the bulk modulus amplify, but the
  averages did at 1537 nodes of 2.1 M (water's Q of 10000 dilutes the P loss of a seabed node
  while its S loss is the rock's), whose 1/Qp is raised to their shear part. The line's OBS
  sit on the last water node above the seabed, so each hydrophone's explosion meets water
  alone. At 50 m a gradient with Q needs 23 GiB on the CPU and 12 on a card: an elastic
  stand-in (`elastic-true.toml`, `elastic.toml`) fits the GTX 1080s, one with Q only gauss's
  memory. **Its gradients are rebuilt from the band** (`reconstruct = true`, 0.75 GiB a
  card): replayed, planned at 7.05 GiB of a card's 8 (a segment's 795 copies of one padded
  field), it ran out of memory at its first shot on the cards (25 Dec 2026, cause not
  traced), so a plan within a GiB of a card's memory is no promise that it fits. **The four configurations pin `dt`, `pml_vp_max` and
  `optimised_for`**, so the true model's traces and the start's share their sampling
  (`Observed::check` refuses traces of another length): change them in all four at once.
  (7) **Its first inversion moved nothing** (the log's "GO_3D_OBS: the elastic stand-in's
  first inversion, its steps capped at the OBS", 2026-12-25): ten iterations on both cards
  (14.5 h) took the misfit to 73.5% and left the model 0.997 as far from the truth, since
  every step's largest change, at `max_step`, fell on a few nodes at the OBS (the water's
  $v_p$ at one, free below `fixed_above`, rose from 1491 to 2378 m/s), and the 3.6 M other
  unknowns moved by 0.03–0.05%. So both inverting configurations hold the water
  (`fixed_fluids`) and taper the update within 1 km of each OBS (`source_taper`). **A misfit
  that falls is no sign of a model that moves**: compare it with the truth by depth
  (`examples/go_3d_obs/compare_depth.py`), and read the iterations' `largest_change`
  (relative to the value as it stood, where `max_step` caps a change as a fraction of the
  start's): one that tracks $0.1/(1 + x)$ step after step is one node taking every step.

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

- **Subnormal numbers are flushed only when asked** (`vibe-rations --flush-subnormals`,
  `simd::flush_subnormals`, `simd::Subnormals`; the log's "Subnormal numbers ahead of the
  first arrivals", 2026-12-22). Ahead of every first arrival the stencils' precursors climb
  from nothing through the subnormal numbers (below $1.2 \times 10^{-38}$), and an Intel CPU
  leaves each operation on one to microcode, 100–170 times slower (0.4–0.9 ns a value
  against 66–87 on the cloud's Xeon). In `examples/layered.toml` up to 4.4% of all values
  are subnormal at once (step 54), all within the first 216 of 1,666 steps. The option sets
  MXCSR's flush-to-zero and denormals-are-zero flags. What the code doesn't show:
  (1) **a short run's speed is not the machine's** on an Intel CPU:
  `examples/explosion.toml`'s whole run goes at two thirds to four fifths of the speed it
  has flushed (67–83 Mcell/s against 88–120 in ten pairs of runs made in turn; 21% less time
  by the median of fifteen pairs, 9–33%), and `layered.toml`'s steps 26 to 100 take 45–56 ms
  each where its later ones take 12–15 (its whole run 11% less time flushed, its gradient
  14–17%). So time a build's steps after the grid has filled, as the log's "A row's
  derivative in one pass" does; the planner's built-in profiles were read off whole runs
  and include it.
  (2) **Flushed is round-off away, not the same bits**: $3 \times 10^{-7}$ of the peak after
  the explosion example's 534 steps, $3 \times 10^{-5}$ after the layered one's 1,666, as
  `--fma`. What is flushed is under $10^{-38}$ and the scheme is linear, but a change of any
  size sooner or later moves how a sum rounds at a larger value, and from there two runs
  collect round-off apart: nothing lies between the same bits and round-off apart, so
  never expect a small perturbation to stay small. (3) **Only where this process's CPU
  does all the stepping** (`flushing_fits` in `main.rs`): refused with `--gpu` (a card
  keeps subnormal numbers at no cost, and is the default's bits), with `--remote` and
  `remote` (a run server flushes if it was started with the option, and its runs say so),
  with `--worker` and `worker` (a spread inversion is one worker's bit for bit only while
  every worker computes alike), and anywhere but on an x86-64 CPU under Linux
  (`simd::FLUSHES`): the threads a run server and an inversion start themselves flush only
  because Linux starts a thread with the flags of the one that started it, which a unit
  test holds, and on a system that starts each with the default's a run would flush in
  some threads and not in others while its record said flushed. (4) **By the letter it
  is undefined behaviour in Rust**: the compiler assumes the flags as a program starts
  with them (the standard library's documentation of `_mm_setcsr`, deprecated for it), so
  what it evaluates itself keeps subnormal numbers. A C program that GCC links with
  `-ffast-math` stands there too, and the flushed files are the same bytes whether the
  option or a preloaded C constructor set the flags; but that is why it is the program's
  option and off, never a library's default, and why `simd::flush_here` is inline
  assembly. (5) **The option is the program's** (`main.rs` calls `flush_subnormals` and
  gives the pool's threads `flush_here` to start with; Linux would start them with their
  parent's flags anyway), so no test binary, and none of CI or the report's experiments,
  can be flushed by its environment: there is no variable for it, on purpose. A run's
  record says `"subnormals": "flushed"` and leaves the default unsaid
  (`skip_serializing_if`), so the default's files are what they were, byte for byte.
  (6) **A flush inside the loops was thought through and left**: its threshold would be in
  the fields' own units, which follow the source's size, and the layers' memory and the
  sponge decay through the same range, so every pass would need one; and it would move
  every machine's bits at once. (7) Not measured: gauss's and noether's CPUs (Intel's, so
  most likely alike), an AMD CPU, ARM.

- **A row's derivative is one pass** (`fd::weighted_differences`, `fd::sum_of_terms`; the
  log's "A row's derivative in one pass" and "The one pass at eight terms", 2026-12-22).
  `Stencil::forward` and `backward` add a value's $L$ terms in a loop compiled for the
  stencil's half-length (`differences` dispatches on it, 1 to 8), the sum kept in a
  register, where each term was a pass over the row that read and wrote the scratch row.
  **The order of the terms is the bits**: the nearest pair's product first, then each pair
  outwards added to the sum through `A::product_plus`, as a GPU's kernels add them a node at
  a time; `a_row_in_one_pass_is_a_pass_for_each_term_bit_for_bit` holds the pass against a
  pass a term at orders 2 to 16, with both arithmetics, on rough values, and fails if the
  terms are added in another order. A new stencil length needs its arm in `differences`. A
  step takes 2% less time for it at order 4, 4–5% less at order 8 and 10–12% less at orders
  12 and 16, on one thread and on four of the cloud's Xeon alike (the longest runs'
  figures; by the run, 3–7% at order 8). **The eight-term arm writes its three arrays out,
  and only that arm**: `std::array::from_fn`, which builds them for the other seven, the
  compiler leaves out of line at eight terms, two calls from every derivative of every row,
  7–8% of a step at order 16. Don't tidy the arms into one form without timing every order:
  written out at every length each loop is the committed one or shorter and the default
  order 8 takes 1.3% (± 0.4%) longer, and filled by a loop order 4 loses 1–3%. A row is
  short (129 values in the timings), so the code around a loop weighs about as much as the
  loop, and a kernel is one function holding all eight lengths' loops, placed and allocated
  as a whole: the eight-term arm's change, which order 4 never runs, made order 4's
  velocity half 3% slower and its stress half 1.7% faster, a step the same. A kernel
  compiled for one length alone gained nothing on four threads and 1.8% on one. **The
  commit's message (2a5b756) says more, 23–25% on one thread, and is wrong**: those were
  whole programs timed one after the other on a machine whose speed swings by 20–30% within
  minutes (main's own one-thread speed came out at 36.9 and 47.3 Mcell/s five minutes
  apart). **To compare builds' loops on a shared machine, step them inside one process, a
  few steps of each in turn**, and take the median over the rounds of one's time over
  another's: a crate that depends on the checkouts under different names (the log's entries
  say how). For a per cent that takes hundreds of rounds and more than one process: a
  ratio's standard error from its rounds was 0.004–0.006, and the same two builds an hour
  apart gave 0.968 and 0.942. Read the machine code to find such a thing (`nm`, `objdump`),
  and time it before believing what it is worth.

- **A search's first trial is the iteration's gradient run** (`Inversion::iterate`,
  `Inversion::full_steps`, `inversion::search_bytes`; the log's "The line search's first
  trial as the gradient run", 2026-12-22). An iteration was a forward run per shot for each
  trial of its search, then a gradient run per shot at the step taken, whose forward half
  stepped the accepted trial's runs again: the lead the log's "Inversions on a GPU" left.
  Now a step L-BFGS scales by its pairs is tried with the gradient run at once, and taken,
  that run's gradient is the iteration's. What the code doesn't show: (1) **the same bits.**
  A gradient run's misfit is its forward run's (`Misfit::value` is the first half of
  `evaluate`), so misfits, steps, pairs and models are what they were: a unit test holds
  three inversions together over seven iterations, and 28 inversions from the command line
  write main's model files byte for byte. A change that makes a gradient run's forward
  traces differ from a forward run's, on any device or worker, would break that.
  (2) **The rule is counted, not guessed**: in those 28 inversions a stage's first step,
  the gradient scaled to `initial_step`, was taken whole in 8 of 31 searches, and a step
  the pairs scaled in 66 of 68, all 16 that followed a stage's shortened first step among
  them. A first trial not taken costs a gradient run where a forward run would have done,
  $g - 1$ forward runs more for the one saved otherwise, so it pays above $1 - 1/g$ taken:
  79–82%. So the guess is tried with a forward run; a scaled step with the gradient run,
  unless the last scaled step was shortened, and then with a forward run until one is
  taken whole (`full_steps`, true again at each stage's start). A rule that waited for the
  search before to take its first trial, written first, saved 16 rounds of forward runs
  fewer there. (3) **The gain is counted in runs** (`inversion.json`'s `forward_runs`):
  7% over the 28, 9–14% where a stage has five iterations or more, tending to
  $1/(1 + g)$ of an iteration, 15–17%; a step shortened once in ten iterations left 3.5%.
  This cloud machine's clock swings by 10%: five timings in turn gave 41.4 against 37.6 s
  (medians) for a six-iteration inversion that counts 11% less. No card has run it.
  (4) **Memory**: the gradient run is made inside the search, which holds its direction,
  the trial and the bounds' flags (17 bytes an unknown) where the gradient run after a step
  held the step (8), so the peak is 9 bytes an unknown higher, in the plan and exact
  (`Plan::inversion_memory`, `counts_what_an_inversion_allocates`). `iterate` takes the
  pairs out of the inversion for the search, so it adds their bytes by hand. A first trial
  not taken is dropped before the next trial's run, model and gradient with it.
  (5) **The planner follows** (`web/src/settings.rs`'s `estimate`): an iteration is a
  gradient per shot, and a trial's forward run per shot where its step is a guess: a
  stage's first, and every iteration where L-BFGS remembers no steps (`memory = 0`),
  which the plan counts for it (`memory::Inversions::guessed_steps`). The times
  its tests hold were measured with a forward run for every trial, and are held against
  the count as it was (`eager = false`): a time measured from now on goes against
  `estimate_time` itself. (6) A gradient run that fails as a first trial is left to the
  forward run to speak for, so a refusal reads as it did. Truncated Newton's iterations
  (`newton_iterate`) search with forward runs still, and leave `full_steps` alone.
  (7) **Three studies count L-BFGS's work themselves**, a forward run a shot for each
  trial and a gradient run a shot for each iteration (`studies/hessian_disk.rs`,
  `hessian_study/disk_probe.rs`, `hessian_study/transmission.rs`), and so count a forward
  run that is no longer made for each first trial taken. Their files are what they were
  (trial counts, misfits and models are, and a budget of work ends on the same iteration),
  and where L-BFGS is set against Newton's steps at the same work the count errs against
  L-BFGS, which came out ahead. Left as they are: the report's disk experiments depend on
  those files. A new study should take `Inversion::speed`'s `forward_runs`.

- **The impedances and the Lamé parameters as unknowns** (`[inversion] parameters = ["ip",
  "is", "rho"]` or `["lambda", "mu", "rho"]`, ρ optional; `src/parametrisation.rs`,
  `Inversion::family`, `speeds_at`, `project_family`, `add_curvature`; paper 2, 2026-12-22).
  (1) **The model stays vp, vs and ρ**: a family's unknowns are the relative changes
  $y = q/q_0 - 1$ of its parameters at each node, so the gradient is
  $\mathrm{diag}(q_0) J^T$ of the velocities' with $J = \partial v/\partial q$ at the model
  (not at the start), and the full product adds $\sum_i g_i \partial^2 v_i/\partial y
  \partial y$ (`add_curvature`): without it the product was $2.9 \times 10^{-2}$ from the
  gradient's differences, with it $4.1 \times 10^{-6}$. Every family branch returns before
  the velocities' code, which is untouched, so vp, vs and ρ invert as they did, bit for bit.
  (2) **Bounds stay in vp, vs and ρ** (`Parameter::held_as`); the projection rewrites a
  node's unknowns only where a bound moves its model, since `pinned_unknowns` compares
  them exactly.
  (3) **Both of a family's speeds, or neither** (`check_settings`), so that every model the
  projection makes has unknowns; and no quality factor beside them (`project_losses` reads
  vp and vs from their unknowns). (4) `Model::values` gives nothing for them (the model
  doesn't hold them), `Parameter::from_name` doesn't know them (the page's pictures are of
  vp, vs and ρ), and `gradient_of(Parameter::Vp)` is None in such an inversion. (5) The
  Hessian study's blocks in each family (`studies/hessian_study/surveys.rs`, the `_psf`
  cases) are made the same way, from Born runs of each family's bumps; at the homogeneous
  start the Gauss–Newton blocks are $C^T B C$ of the velocities' to $3 \times 10^{-9}$.

- **The FWI tab offers every misfit a run takes** (M7, after main's misfits against cycle
  skipping, 2026-12-18; the `web-app` skill, "FWI"). Main added `envelope`, `wasserstein`
  and `awi` to `MisfitKind` (the note "Misfits against cycle skipping"), and the long-offset
  examples write them in their first stages, but the Misfit select and each stage card's
  offered L2, time shifts and phase alone: a select given a value none of its options has
  shows nothing (`selectedIndex` -1) and says nothing, so `long-offset-1km-awi.toml`'s first
  stage read as a blank select. Both now offer the six as config.rs names them, "Envelope",
  "Wasserstein" and "Matching filter" (`awi`, after its Wiener filters), and the Misfit
  field's help says what each compares, after whom, that AWI's longest lag is `max_shift`,
  a quarter of the record by default, which the form leaves in the TOML, and that on the
  long-offset Marmousi2 survey none of the three beat L2. **When `MisfitKind` gains a kind,
  both selects in index.html (`#fwi-misfit`, `#fwi-stage-card`) and form.test.mjs's
  `MISFITS` must follow**: nothing ties them to config.rs. The browser's inversion runs each
  on sphere-inversion (two iterations, about 10 s each; the misfit 58.5 and 18.9% of the
  start's with the envelopes, 64.9 and 41.3% with W₂, 92.4 and 79.7% with AWI, L2's 53.1
  and 21.1%). "Matching filter" is 101.4 px in 14 px DejaVu Sans, where the Misfit select
  shows 112 (its width inside the border less 36 px; 114 from its outer width, as the notes
  below count it), at 320, 360, 412 and 1280 px with a mouse and under a finger, and 86.9
  px at a stage card's 12 px, where its select shows 228 px or more; with WCAG 1.4.12's
  spacing 128.8, the Misfit select's column growing to 129 (`max-content`), and 110.4 in a
  card.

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

- **A link opens at once on a run server's page, unless the page can't plan it** (M7, the
  form's review, 2026-12-18, and B3's, 2026-12-23; the `web-app` skill, "The editor"). A link's configuration was set up as soon as the page
  opened it, as an opened file is; on a page `vibe-rations serve` serves, that set the run
  up on the server with no click: a link of 1.49 KB for a 301 × 301 × 201 grid took the
  server from 7 to 795 MiB as the page loaded, held until the page was left. Whoever sends a
  link chooses its size, not whoever opens it, the default address (127.0.0.1:8088) is
  easily guessed, and the server's memory is shared: short of it, a set-up first lets other
  runs' finished wavefields go (`evict`), then refuses theirs (507). So there
  (`openShared` while `state.compute` is "server") the link's text is put in the editor and
  listed under "Yours" as before, and waits for Apply as an edit does, the Apply bar saying
  "From a link, not set up yet" (`state.linkWaits`, `markEdited`); opened as the page's
  first, nothing is set up until then, and pasted over a run, the run stays. In the browser
  the visitor's own memory is at stake, under the page's own limit, so a link is still set
  up at once. Copy link says so on a server's page. The words are 170.5 px in 13 px DejaVu
  Sans, two lines at most in the bar at 320, 360 and 1280 px (the sidebar), one at 412, as
  "Edited, not applied yet" is. **Since B3 (2026-12-23) the reason is gone, the wait not**:
  Apply plans the link's configuration on the page and nothing reaches the server until Run
  (the note "The page's runs on the server"), so what a link costs is the visitor's own page,
  a plan and a plane at most 4096 × 4096 nodes. **So a link opens at once there too**
  (2026-12-23, the owner's decision), planned on the page and nothing on the server before
  Run, **except one the page can't plan** (`planned()`'s `fallback`: model files too large
  for its WebAssembly, layers unphysical under spheres), which the server would set up,
  paused, to show it, and which still waits for Apply. `openShared` puts the text in the
  editor without setting it up, plans it (`serverDecides`), then sets it up if the page can
  plan it and nothing has taken its place meanwhile (a ticket of `exampleLoads`, the
  editor's text); the plan and its survey are the next `planned()`'s, so the check costs
  nothing more. The Apply bar is hidden while it plans (`state.linkPlanning`), else it
  flashed "From a link" for every link. Any other refusal (a missing model file, a model no
  rock could be) is the set-up's to say, as in the browser. Copy link's words: "opened on
  this run server, Run sets it up there" (they said "it waits for Apply, and Run sets it up
  there", and before B3 "set up there once Apply is pressed"). `editor.test.mjs` holds both:
  a link opened with nothing asked of the server before Run, and runs.test's `hidden`
  waiting with "From a link, not set up yet" until Apply sets it up there, paused.

- **A configuration's error is said at its place, under the editor** (M7, the editor,
  2026-12-18; the `web-app` skill, "The editor"). (1) **The place as the editor counts it**
  (settings.rs's `config_error` and `place`, lib.rs's `configError`): toml gives a span of
  bytes for its own parse errors and for what `Config`'s reading refuses, an unknown key
  (`deny_unknown_fields`) at the key, a wrong type at the value, a missing key at its
  table's header; errors found after the reading (a receivers' line of no receivers) have
  none, and are said without Show, as is a table missing from the root, whose span is empty
  at the start of the text: "Line 1, column 1" named a comment line in every example, and
  Show went there, where nothing is wrong. It is the first mistake the reading meets, not
  the first in the text: toml parses the whole text before it reads any of it, and reads a
  table's keys and the root's tables in an order of its own, not the text's (an unknown key
  on line 22 was said after a wrong type on line 23, `[boundary]` on line 33 before
  `[time]` on line 22), so the README doesn't say "first". The line and column count
  characters (scalar values) from 1; `from` and `to` count UTF-16 code units, as HTML's
  selection APIs count in the code units of a textarea's API value, which has its newlines
  normalised (the HTML Living Standard, 4.10.11 and 4.10.20; Infra's "normalize newlines"),
  so a CRLF (TOML v1.0.0's other newline) or a lone CR is one break of one unit. toml's own
  message isn't reused: it counts lines by LF alone and falls back to bytes for a column at
  a multi-byte character. Tested over every example with LF and CRLF, each place against
  toml's own line and column (at an ASCII place, with LF, where they agree) and selecting
  what it names in the textarea's value. (2) **Said once typing has rested a second**
  (editor.js's `REST`): the line is a polite status (`role="status"`, WCAG 4.1.3), heard
  each time it changes, and a typist pauses for the form's 300 ms mid-word; a text that
  reads clears it at once, and a text put there whole (an example, a file, a form's edit) is
  said at once. Nothing but Show touches the selection, so the caret never jumps; the editor
  is `aria-invalid` and described by the line while it says something (WCAG 3.3.1). One more
  read of the text a pause: under 0.1 ms for every example in Node's WebAssembly. A failure
  of the reading itself is said as the reason (config.js's `configError`), so the form and
  the plan still follow the text. (3) **Show** finds the place again in the text as it is,
  selects it with the focus, and scrolls the editor to it: Chromium doesn't scroll a
  textarea to a selection set from a script, and lines wrap on a phone, so `depthOf`
  measures the place on a hidden copy of the text wrapped as the editor wraps it. (4) The
  form's line at the top says the same reason (config.js's `placed`), where it quoted toml's
  lines, run together. "Show" is 37.8 px in 14 px DejaVu Sans, on a button as wide as its
  word; the reason wraps; at 320, 360, 412 and 1280 px nothing runs past its box; the line's
  colour is 5.05:1 light and 7.38:1 dark.

- **Copy link puts the configuration in the page's address** (M7, the editor, 2026-12-18;
  the `web-app` skill, "The editor"). (1) **The format** (share.js): the text's UTF-8,
  raw DEFLATE (RFC 1951) from the browser's `CompressionStream("deflate-raw")` (the WHATWG
  Compression Standard), base64url without padding (RFC 4648, sections 5 and 3.2), after
  `#config=`; no library, and the hash never goes to a server with a request. Another key
  would be another format. The 2D explosion's 2185 characters are 1540 in a link (1548 with
  `#config=`), and the examples' 1505 to 2734 are 1015 to 1922, so a whole link is 1.0 to
  2.0 KB (Chromium's DEFLATE; editor.test.mjs's 1603 for 2213 is its edited text's hash).
  (2) **A
  bound of 1 MiB of UTF-8, and the reading stops there**: the largest example is 2.9 KiB,
  but a DEFLATE stream expands up to 1032 times (a 258-byte match from two one-bit codes),
  and the standard decompresses a whole chunk before the reader sees any of it, so share.js
  feeds the decompressor 1 KiB at a time, each write waiting for the reader (the transform's
  backpressure): a bomb of 64 MiB in 65 KB is refused after 1.06 MB read (share.test.mjs
  counts what the decompressor gives, and what it is given: Node's inflates only as it is
  read, so a payload written whole there gives no more, where in Chromium the same bomb took
  39–49 ms to refuse against 6–9 sliced; checked 2026-12-18, when a write of the whole
  passed every test). Copy link refuses a text over the bound, which no page
  would open. A link that isn't base64url, doesn't decompress (cut short; bytes after the
  last block, which Chromium refuses as the standard says and Node's DecompressionStream
  doesn't, so only editor.test.mjs checks it), isn't UTF-8 or is empty is refused in words.
  (3) **Opened as a file is**: under "Yours" as `shared.toml` (`openConfiguration`), its
  model files the visitor's to open (a link can't carry them, and Copy link says so, naming
  them); on a run server's page too, unless the page can't plan it, which waits for Apply
  (the note above, "A link opens at once on a run server's page, unless the page can't plan
  it"). The refusal is said again once the example set up in its place is (`state.notice`), as
  that set-up clears the error box. (4) **The address keeps the link until another
  configuration takes its place** (an example chosen, a `.toml` opened, a server's run
  attached: `forgetLink`), so a reload opens it again and an edit after copying leaves the
  link as copied (the line saying it was copied goes: `followText`); `history.replaceState`,
  so nothing is reloaded or added to the history, and a link pasted over the page's own
  address (a `hashchange`, no reload) is opened too, while the page starts as well (the
  first set-up opens the latest: opened at once, it reached for a solver not yet there).
  The query is kept (`?threads=`,
  `?example=`, which the hash overrides). (5) `util.copy` now says whether it copied, so the
  line says "Copied" or that the link below is selected.

- **The FWI tab's stages are cards, put in first** (M7, the FWI form, 2026-12-18; the
  `web-app` skill, "FWI"). (1) **Add a lower stage puts one before the first**, below half
  its corner (or half the sources' dominant frequency, `settings`'s `source_frequency`,
  `Measure::source_frequency`, before the traces as recorded), with its iterations:
  frequency continuation goes from low to high, so a stage appended after an as-recorded
  last one would be one the visitor must reorder by hand. Half the corner after the sphere
  study, whose "L2 below 6 Hz (3), then all (3)" halved the 12 Hz Ricker (the research
  log). On none, it writes two, the low-passed one and the traces as recorded, each with
  the inversion's iterations, which go: `InversionConfig::stages` refuses `iterations`
  beside stages. Taking out the last stage writes its iterations back, so the inversion
  runs as many on the traces as recorded. (2) **`settings::edit`'s `insert`**
  (`{path: "inversion.stage.N", insert: {...}}`, `ArrayOfTables::insert`): the new table
  has no position, so toml_edit writes it after the table it meets before it, the entry
  before (its mutes included) or the parent, and the entries from N on keep their own
  mutes and comments; taking it out again gives the text back character for character
  (`puts_in_and_takes_out_inversion_stages`, every example). A stage's keys in the
  README's order (`KEY_ORDER`: `max_frequency`, `misfit`, `iterations`). (3) **Mutes stay
  in the TOML**: a card says how many its stage has, and they go with it; the form edits
  none, as a mute's nine keys are a study's, not a form's. (4) **The iterations field steps
  aside** while there are stages (hidden, where it was disabled with a title), and the
  total is said under the cards, as the inversion counts its iterations over every stage
  ("iteration 2 of 2, stage 2 of 2"). The cards' controls are 12 px, as a snapshot's:
  "as recorded" is 70.8 of the 88 px shown at 320 px (82.5 at 14 px), and every part fits
  at 320, 360, 412 and 1280 px with three stages.

- **The FWI form holds the rest of `[inversion]`** (M7, the FWI form, 2026-12-18; the
  `web-app` skill, "FWI"). (1) **Rebuilt, replayed or by machine**: `reconstruct` left out
  is "By machine", with a line under it saying what that is, rebuilt where the inversion
  runs alone on a CPU, as the page's do (`InversionView` steps on `Compute::Cpu` alone, in
  the browser and on a run server), so the memory line shows the same with "By machine" as
  with "Rebuilt" (form.test.mjs checks it). Where the model attenuates the gradients replay
  checkpoints whatever the machine (`Inversion::strategy`), so the line says that instead
  (form.js's `sayByMachine`, from `settings`'s `model.attenuates`; fixed 2026-12-19: it
  said rebuilt), and Rebuilt is refused. (2) **A step factor emptied goes from the TOML,
  and `[inversion.scale]` with the last that isn't 1** (form.js's `editScale`): an empty
  table says nothing. A new one lands after `[inversion]`'s keys and tables, before the
  next root table (a table `set` makes below the root has no position of its own, and
  toml_edit writes it after the table before it), in
  every example (settings.rs's
  `edits_the_inversions_depths_wavefields_receivers_and_factors`). (3) **The receivers'
  runs show only with the illumination divided by**, as the floor: the receivers' side
  multiplies the sources' (`illuminate_from_receivers` does nothing without a water level).
  What a run refuses, a factor of 0, a `fixed_below` above `fixed_above`, receivers' runs
  beside `hessian_probes`, is written as typed, and Invert or Gradient stops at once saying
  why ("The inversion stopped: [inversion.scale] vs must be positive, not 0",
  `check_settings`), as `invert` does: no guard of the form's to drift from it. The FWI
  tab's memory line says nothing of it before (fixed 2026-12-18: this note said it did):
  `memory::estimate_synthetic_inversion` doesn't check `[inversion]`'s settings. (4)
  sphere-inversion's absorbing layers begin at 170 m, so a `fixed_below` there or deeper
  frees as many unknowns as none; the test holds it at 120 m (3840 of 7680). Measured with
  every part open and every help shown at 320, 360, 412 and 1280 px over five examples:
  "By machine" is 82.5 of the select's 114 px shown, and nothing runs past its box.

- **The FWI tab's fields speak plainly** (M7, the FWI form, 2026-12-18; the `web-app` skill,
  "A field's help"). (1) **Every field is named in words with its ⓘ help** (help.js, as the
  Settings tab's), the help from config.rs's doc comments, the README and these notes:
  "L-BFGS pairs" is "Steps remembered", "First step" and "Largest step" "First step's largest
  change" and "Any step's largest change", the water level "Illumination floor" (its help
  says the term), `fixed_above` "Held fixed above (m)", and each bound names its parameter,
  end and unit ("vs to (m/s)"), where a second "to" said nothing. (2) **The Settings tab's
  layout** (`.line`, `.group`, `.check` in `#fwi-fields`, which the form disables with its
  own), and the rarer fields folded in three `<details>` (Steps; Weights and illumination;
  Where the model may change), as the bounds were, so Gradient and Invert stay near the
  top of the tab; the true model is a field of its own, always shown (its `<details>` was
  open by default). (3) **The floor shows only where the gradient is divided by the
  illumination**: `Inversion::new` takes `water_level` only then. (4) The misfit's select
  is a `.line.wide` (114 px shown at every width): "L2 waveform" is 90.7 px in DejaVu Sans
  at the field's 14 px ("Matching filter", since, 101.4: the note "The FWI tab offers every
  misfit a run takes"). Measured with every part open and every help shown, at 320, 360, 412
  and 1280 px over five examples: nothing runs past its box.

- **The Settings form reaches what the configuration holds** (M7, its sections, 2026-12-17;
  the `web-app` skill, "Settings sections"). (1) **A source's mechanism is picked, not
  typed** (`settings::edit`'s `{path: "source.N", mechanism}`, `set_mechanism` and
  `mechanism_as`; form.js's `showMechanism`): the one chosen is written in place of the one
  there (else before the wavelet), and the others go, as a run takes exactly one
  (`SourceConfig::mechanism`); the comments on the old one's line and above it go with it,
  since they describe it, and the blank lines above it stay. The size carries over: an
  explosion's, a force's or a tensor's largest component, a fault's $M_0$. Where the new one
  can say the same source it does (an explosion or a fault as its moment tensor, an
  isotropic tensor as an explosion), else a force down, or a vertical strike-slip fault
  along $x$ (strike 0, dip 90, rake 0: $M_{xy}$ alone, LOH.1's). A fault's tensor is rounded
  to its largest component's seven figures: `source::double_couple`'s sines and cosines left
  0.005 beside $8.7\times10^{13}$ (cos 90° is $6\times10^{-17}$), which reads as a value
  someone set, single precision keeps about seven, and seven fit the field (two columns of
  the six, 104 px each at 320 px; "-8.660254e13" is 100.5 in DejaVu Sans, three columns
  showed "-8.6602"). **A force is its three components**, not a direction and a size: the
  configuration writes three, so a read and an edit are exact, and a direction would need
  angles and a convention config.rs doesn't have. **Sizes are named with their units, which
  the wavelet sets** (`SIZES`): a Ricker peaks at 1, so its sizes are peak moment rates
  (N·m/s) or forces (N); a Gaussian has unit area, so they are final moments (N·m) or
  impulses (N·s); in 2D, per metre of the line source; the ⓘ's name follows
  (`renameHelp`). A number outside $10^{-4}$ to $10^{6}$ is written in exponent form, in the
  TOML and the field (`float`, Rust's `{:e}`, the shortest that reads back and valid TOML),
  so a size reads "1e10", not "10000000000.0", and one too long for its field ends in "…"
  rather than looking shorter. (2) **The receivers' lines and points are cards** as the
  layers are (`#receiver-lines`, `#receiver-points`, `LINE_COLUMNS`, `POINT_COLUMNS`): a
  line's ends a row each and its count under them, so the cards keep the order the fields
  are reached in. A new `[[receivers.line]]` or `[[receivers.point]]` goes after those there,
  before the table that followed them, from, to and count in that order (`KEY_ORDER`). Add a
  line puts one along $x$ on the surface, one receiver per node between the side layers, as
  the examples' lines are (without a free surface, on the first node under the layer at the
  top); it may repeat the example's own, which is still the likeliest start. In an
  inversion it keeps half the stencil's nodes from the layers (form.js's `clear`; fixed
  2026-12-18), as sphere-inversion's and Marmousi2's lines do: up to them, sphere-inversion's
  new line had 6 of its 20 receivers reading velocities the layers damp, and `invert` warned
  that the gradient was approximate. The last line
  or point can't be removed (a run without receivers records no traces), and a count that
  isn't a whole number from 1 is refused in the field, as `positions` would refuse the
  configuration and the form could no longer read it. (3) **A section an edit adds goes
  where the examples have theirs** (`SECTION_ORDER`, `section_position`): after the last
  table of the sections before it, so a first `[[snapshot]]` lands before `[output]` and
  `[inversion]`, and the 2D switch's `[scheme]` after `[time]`. toml_edit writes tables by
  their document positions, a tie in the order it meets them, and meets a new key last; a
  table without a position takes the one before it, so before this every new section went
  to the end, after `[inversion]` and its stages. (4) **The snapshots are cards** (form.js's
  `fillSnapshots`, from index.html's `<template id="snapshot-card">`, kept in place while
  there are as many, like `fillRows`): field and plane are selects, `at` is named for the
  axis along the plane's normal ("at y (m)") and hidden for a volume, the clip for the
  field's unit (m/s or Pa). A volume is written as `.npy` alone (snapshot.rs skips its PNG),
  so choosing one writes `formats = ["npy"]` when it lacks npy, and its PNG box is disabled;
  the last format, an interval or clip that isn't positive, are refused in the field (set-up
  would refuse them: `Simulation`'s layout). The page writes no snapshots, a run server's runs
  and `vibe-rations run` do; the page only opens an example on its first. Add a snapshot is
  a $v_z$ section on the $x$–$z$ plane through the first source, ten over the run. A key the
  form adds to a table that has others goes at its end, in the order edited. (5) **The
  side layers' plain damping (`pml_sponge`) and `surface_slope` show only with a free
  surface**, as config.rs gives them meaning only there; hidden, what the TOML holds stays.
  Their help is the README's and the notes' numbers (LOH.1's 4.1 to 14.0%, Lamb's 3.3–3.8%
  to 1.3–2.3%), so it says when to set the damping to 0 and why the slope is off. The
  damping's name is "Side layers' damping", not "sponge": config.rs's "plain damping".
  **Interfaces** (`[model] interfaces`) is a select under the layers, hidden for a model
  from files; set, it writes a `[model]` table before the first `[[model.layer]]`, where
  toml_edit puts a new parent of an array of tables. **Results in** (`[output] dir`) is a
  text field; emptied, its key goes and the field shows the default, "out" (an edit with
  `null`), rather than an empty path being written. It is what `run`, `gradient` and `invert` write into, not a run
  server's (its runs keep their results with them), and the Plan tab's Results in, given,
  takes its place as `--out`. (6) **The layers' and spheres' quality factors are two more
  columns** (form.js's `qualities`), empty where nothing is lost that way, which removes
  the key: qs's placeholder is ∞, qp's the $Q_p$ an empty qp runs at, $\tfrac34
  (v_p/v_s)^2 Q_s$ (model.rs's `losses`), which is also the most a qp may be, so it is cut
  to a whole number, not rounded (67.7 or 68 for 67.66 would be refused if typed). A quality
  factor under 5 or a qp past that is not refused in the field: the plan says why in the
  memory line, in the model's words. JSON has no infinity, so `qs = inf` reads as empty,
  which means the same for qs (a qp of inf beside a finite qs is refused anyway); a model
  whose quality factors are all inf still attenuates (`ModelConfig::attenuates`), so its
  gradients replay checkpoints and Rebuilt is refused while the form shows nothing lost:
  rare, left. Add a layer and Add
  a sphere copy the quality factors of the layer they start from. Nine numbers in a row gave
  a sphere's each under 64 px in a fieldset of 441, so spheres, and layers with them, are
  cards up to 600 px. **`[attenuation]` is a fieldset of its own, shown where the model
  attenuates alone**, as config.rs gives it no meaning otherwise (hidden, what it holds
  stays): the mechanisms a select of 1 to 5, the band both ends or neither (one alone waits
  for the other, as an inversion's range does), the reference frequency removed when
  emptied (`data-optional`). **Its defaults are said in numbers**, as placeholders and in a
  line under the fields: settings.rs's `attenuation_defaults` repeats the rule of
  `simulation::mechanisms`, which isn't public (the two decades up to the sources' highest
  frequency, 2.5 times a wavelet's; the speeds at their dominant frequency), and
  `the_attenuations_defaults_are_a_runs` checks it against the plan's in every example with
  layers. **The FWI tab inverts such a model as `invert` does**, its quality factors held
  (the note "Gradients and the Hessian with attenuation"): its gradients replay checkpoints
  whatever the machine (`Inversion::strategy`), which the memory line counts, and Rebuilt
  is refused, in that line and when Gradient or Invert starts (`attenuation::not_rebuilt`'s
  words); the layers' help says so. **The true model doesn't follow the start's edits**,
  so the test puts it back after giving the layer a $Q$ (The start with a sphere). Its
  sphere loses as the rock at its centre does (`default_truth`, fixed 2026-12-19): one that
  lost nothing differed in a way no step of $v_p$, $v_s$ or $\rho$ makes. That rock is one
  of the start's spheres where one holds the centre (fixed 2026-12-20): Add a sphere puts
  one in the middle, where the true one often sits, and given the layer's speeds and $Q$
  the true sphere differed from the start inside it in $Q$ alone (sphere-inversion, a
  sphere added at $Q_s = 25$ in a layer at 40: both 2640 m/s). Where the true sphere
  reaches past what holds its centre, into another layer or out of a sphere, it still
  differs there in $Q$ as in speed. By hand, two
  iterations on the 2D explosion with $Q_s = 30$, $Q_p = 60$ took the misfit to 64.8% and
  49.3% in 5.6 s (the true model left elastic, to 29% and 12.7%, fitting a loss with
  speeds), and on sphere-inversion with $Q_s = 40$, $Q_p = 80$ to 59.9% and 21% in 13 s
  (elastic: 53.1% and 21.1% in about 10 s), its memory 89 MiB.

- **The Settings form speaks plainly** (M7, the form's half, 2026-12-17; the `web-app`
  skill, "A field's help"). (1) **Every field has a name in words and an ⓘ help**
  (`web/www/help.js`): the WAI-ARIA APG's disclosure pattern, a real `<button>` (Enter and
  Space need no handler) with `aria-expanded` and `aria-controls`, named "About <the field's
  name>", showing a `<p class="help">` under the field; the field's inputs, selects and
  textareas are described by it (`aria-describedby`), shown or not, and a table as a whole,
  not each cell, which would repeat it at every one. Closed at first and not remembered:
  kept open, the helps push the controls apart. It stays enabled while the form is disabled
  (a configuration that doesn't read): what a field is for may be why. Its "i" is drawn in a
  ring, as CI's DejaVu Sans has no U+24D8. **The sentences are the configuration's
  documentation in other words** (config.rs's doc comments, the README): nothing ties them
  to the code, so when a default or a limit changes there, its `data-help` in index.html
  must follow. (2) **The Courant fraction's default is said under the field**, the number
  alone in it: "0.85 (default)" measured 96 px in DejaVu Sans (CI's font) and "0.3
  (default)" 87, where the 110 px field shows 81 beside its spin buttons (69 in the 96 px
  field it had), and a placeholder goes once typed over; the sentence also says why that
  default (config.rs's `default_courant`). (3) **The Settings tab's accuracy badge is the
  Plan tab's rule** (`web/www/accuracy.js`, one function both use; words, not colour alone,
  WCAG 1.4.1), from the plan the page already makes of the text as it is edited
  (`state.plan`, through form.js's `planned` hook), so a keystroke asks the WebAssembly for
  nothing more; the plan of the text before, shown while new model files come, is dimmed. A
  grid just under the minimum has two decimals, cut, not rounded, so 3.46 doesn't read as
  the 3.5 it falls short of. (4) **The layers' and spheres' fields are named for their row
  and column** ("Layer 2, vp (m/s)", "Remove layer 2"), set again on every fill, since a row
  kept in place holds the next entry once one above it goes; layers are cards under 440 px
  as spheres were (600 since the quality factors, the note above), so in the sidebar
  always, and each card's names (`::before`) are in the inputs' names (WCAG 2.5.3). (5) **Under a finger (`pointer: coarse`) the Settings and FWI
  tabs' targets are 44 px at least** (WCAG 2.5.5): buttons, selects, fields, the ⓘ, check
  boxes' and radio buttons' labels, summaries and the link; before, a Pixel 7 had 49 under
  it on the Settings tab alone. A fine pointer keeps the sizes it had (the ⓘ 24 px, 2.5.8's
  least). Every label and option was measured in DejaVu Sans at 320, 360, 412 and 1280 px
  against what its box shows (the tightest, "optimised" in the coefficients' select, 69 of
  74 px, as before). `getComputedStyle(control).font` is "" in Chromium for form controls:
  build the font from its parts, or a measurement takes 10 px sans and passes what is cut.
  `web/e2e/form.test.mjs` reads a field's description as Chromium computes it through the
  DevTools protocol (`Accessibility.getPartialAXTree`), as node:test has no Playwright
  `expect`.

- **The quality factors as unknowns** (`[inversion] parameters = ["qp", "qs"]`,
  `Gradient::loss`, `gradient::losses_to_nodes`, `Mechanisms::loss_sensitivity`,
  `Inversion::project_losses`, `studies/analytic_quality.rs`; the log's "The quality
  factors as unknowns", 2026-12-18). A gradient run in a model that attenuates gives the
  misfit's derivative with respect to $1/Q_p$ and $1/Q_s$ too, and an inversion takes them
  as unknowns, beside the speeds or alone, on the CPU, on a device and spread over workers,
  one worker's bits whichever. What the code doesn't show: (1) **no kernel changed.** The
  five sums for $1/Q$ (`Losses`) were made since the gradients with $Q$ held; the chain
  from them to a node's $1/Q_p$ and $1/Q_s$ is the host's, in double precision
  (`losses_to_nodes`), so a card's gradient for $Q$ is the CPU's by construction once the
  sums are. **Its seven terms are each as large as the whole**: with the speeds held at
  the reference frequency, more loss means stiffer unrelaxed moduli, and the modulus's
  change and its $1/Q$'s nearly cancel. Left out one at a time, each failed the first
  model's check, five of them by 0.55–0.92 of the gradient, the shear positions by
  $6 \times 10^{-2}$ and their mean $1/Q$'s move with the nodes' stiffening by
  $3.1 \times 10^{-4}$. So a fault there is a gradient of the wrong size or sign, and the
  check against differences is $7.2 \times 10^{-6}$ to $3.9 \times 10^{-5}$ in the four
  lossy test models (`gradient_for_q` of `verification/identities`). (2) **The unknown is
  the change of $1/Q$ itself**, $x = 1/Q - 1/Q_0$, where the speeds' is relative. $1/Q$ is
  already relative (a modulus's imaginary part over its real one), a node that loses
  nothing at the start can come to lose, and the sizes then match: in the full space a
  unit of $1/Q_s$ moves the data 0.495 times as far as a unit relative change of $v_s$. A
  relative unknown would be weaker by the start's $1/Q$, 25 to 40 times there.
  `[inversion.scale]` takes `qp` and `qs` for the rest. (3) **The bounds are given as
  $Q$** (`qp_range`, `qs_range`: the smallest, 5 or more, then the largest, `inf` for
  nothing lost) and kept as $1/Q$; left out, from nothing lost to twice the most the start
  loses. **A third bound couples the two**: the bulk modulus's own $1/Q$,
  $(v_p^2/Q_p - \frac43 v_s^2/Q_s)/(v_p^2 - \frac43 v_s^2)$, stays at or above zero.
  Below it the scheme holds the bulk modulus lossless (`Mechanisms::unrelaxed`), a kink in
  the misfit, beyond which $1/Q_p$ is felt not at all. The projection keeps it after the
  speeds' (`project_losses`: $1/Q_p$ rises as far as its range goes, then $1/Q_s$ gives
  way), a start beyond the edge is put on it (`onto_the_edge`: a layer without `qp`, the
  nodes of an interface between water and rock; the medium the scheme stepped anyway), and
  on the edge `loss_sensitivity` gives the derivative of the allowed side
  (`BULK_LOSS_SLACK`, $10^{-5}$, for $1/Q$ kept in single precision). $v_p$'s bound follows
  the smallest $Q$ the bounds admit (`Model::stiffening_up_to`), since the scheme steps
  the unrelaxed medium, and a start already past it is refused in words. (4) **A check by
  differences perturbs $1/Q$ by a tenth of itself**, where a speed takes 1.6%: the misfit
  owes about a hundred times less to a relative change of $1/Q$ and is nearly linear in
  it. The inversion's check takes $h = 4 \times 10^{-3}$ of the unknown itself and comes
  out at $3.0 \times 10^{-5}$ alone and $1.9 \times 10^{-5}$ beside the speeds
  (`inversion_gradient_for_q`). (5) **Against theory**
  (`studies/analytic_quality.rs`, the module `attenuating::quality` of the full-space
  study, speeds held, $1/Q_p$ and $1/Q_s$ free on its 125 hats): the solver's gradient is
  Born's $J^T \delta d$ to 0.03% for $1/Q_p$ and 0.01% for $1/Q_s$, Born's sensitivity
  taken by central differences of the medium's own complex moduli with none of the chain
  rule. **What that survey's data see:** a unit of $1/Q_s$ moves them 0.495 as far as a unit
  relative change of $v_s$ and nearly a quarter of a period apart (cosine 0.15: about
  $i\mu$ added to the shear modulus against $2\mu$), so the data tell the two apart. A unit
  of $1/Q_p$ moves them 0.003–0.061 as far: with $1/Q_s$ held it changes $\lambda$ alone,
  an isotropic scatterer that only P excites, and a force's P wave is $(v_s/v_p)^2$ of its
  S wave. $J^T J$ of the 250 unknowns has a condition number of $2.1 \times 10^8$
  ($5.3 \times 10^3$ for $v_s$ alone). One Gauss–Newton step on the solver's data finds
  $1/Q_s$ to 1.25% and leaves $1/Q_p$ 83% off undamped and 18.5% at the best damping,
  since the data's 0.86% of nonlinearity is amplified along its weak directions (on the
  data's odd part: 3.8% and 0.09%). L-BFGS with every node free takes, iteration by
  iteration, the path it took for $v_s$ with $Q$ held (after eight, $1/Q_s$ 46.3% from the
  truth in its support against $v_s$'s 46.4%, cosine 0.94, 0.97% of the misfit left) and
  leaves $1/Q_p$ 99.8% away. **On S-rich data an inversion finds $Q_s$ and not $Q_p$: a
  $Q_p$ that hasn't moved is no sign of one that is right**, so judge the two apart.
  (6) **Workers send the gradient for $1/Q$ back** with the rest (protocol version 5:
  build both ends from the same code), and the memory plan counts the two sums more,
  exactly (`InversionSize::losses`). (7) **The Born run and the Hessian's
  products take a change of $1/Q$** (`Change::with_losses`, `LossChange::deviator`,
  `hessian::add_lossy_factors_change`, `Mechanisms::loss_curvature`; the log's "The Born
  run and the Hessian for a change of $Q$", 2026-12-21), so the products, the Gauss–Newton
  diagonal's probes and Newton's steps take the quality factors as unknowns, on the CPU and
  on a device with its bits. The Born source is `losses_to_nodes` untransposed, and a
  node's own shear $1/Q$, which a change of the speeds never moves, is a node array of its
  own (`deviator`; on a device the tenth value of `moved`) that exists only where the
  quality factors change, so a change that holds them takes the operations it took. The
  rows for $1/Q$ need the bulk modulus's and its $1/Q$'s second derivatives in the losses
  (`loss_curvature`) and the stiffening's curve (`stiffening_curve`). **Their checks sit on
  round-off**: the traces and the gradient owe little to $1/Q$, so their differences'
  round-off doubles as $h$ halves and extrapolation triples it, and the checks take the
  smaller of the central difference's error and the extrapolation's (the Born run
  $\le 2.4 \times 10^{-4}$ against $5 \times 10^{-4}$, the products where $Q$ takes part
  $\le 9.0 \times 10^{-5}$ against $2 \times 10^{-4}$; the transpose $\le 1.8 \times
  10^{-7}$). Twelve terms left out one at a time failed them by $9.4 \times 10^{-4}$ to 1.4,
  and five faults in the kernels failed the bit-for-bit test. Against theory (the
  full-space study's `products_against_born` for the quality factors) the Gauss–Newton
  products are $J^T J$'s to $2.0$–$3.9 \times 10^{-5}$ wherever $1/Q_s$ changes, as the
  speeds' are, and $5.8 \times 10^{-4}$ for a hat of $1/Q_p$ alone, which the data barely
  feel; $1/Q_p$'s rows alone come to $7.8 \times 10^{-5}$–$7.1 \times 10^{-4}$, about as
  close as its gradient is to $J^T \delta d$: the run's error, magnified in rows so weak.
  **The Hessian between nodes has rows and columns for them** (`hessian_block`: five
  parameters a node where the model attenuates, `Block::parameters`; the log's "The
  Hessian between nodes for a change of $Q$", 2026-12-21). A column of $1/Q_p$ or $1/Q_s$
  changes the node's own by its own $1/Q$ (a $Q$ of 100's where it loses nothing,
  `column_change`), and a column of $1/Q_s$ also changes the deviators' $1/Q$ at the node,
  which a change of the speeds never moves. So the gradient run keeps the derivatives with
  respect to $1/Q$ of all six strains at the positions where it kept four (`LOSSY`: the
  deviators last, so the first four are what they were), the deviators' sum for $1/Q$ is
  summed there (`correlate_relaxed_at`), and what the sums gain has the deviators' share
  (`Column::relaxed`, `Lossy::curved`'s fifth). A column's moduli rows take
  `add_lossy_factors_change` where the change has $\delta(1/Q)$ and the old
  `add_relaxed_factors_change` where it hasn't (`add_lossy_factors_changes`, which the
  products share), so the speeds' part keeps its bits. Against the products, the entries
  where $1/Q$ takes part are $1.8 \times 10^{-7}$ apart in the library's test and
  $2.3$–$4.4 \times 10^{-7}$ in the physics test's 3D models (bounded at $2 \times
  10^{-6}$, as the speeds' are); their Born-against-adjoint terms $8.5 \times 10^{-8}$ to
  $2.8 \times 10^{-7}$, more than the speeds' ($5.7 \times 10^{-10}$ to $4.4 \times
  10^{-8}$), not traced. **Weigh the entries in the inversion's units, not by the
  Gauss–Newton diagonal**, wherever a node lies on the surface of water: the library's
  test, all rock, takes each entry per unit of the diagonal's root at its ends, but in
  the physics test's walls and water that put the entries 0.49 apart, every one of the
  largest at the surface node's $1/Q_p$. A fluid node's plane-stress modulus is zero on
  the free surface, so its $1/Q_p$ changes nothing and both sides' entries there are
  round-off, which the diagonal's tiny root made the largest of all. Per unit relative
  change of the speeds and density and per unit of $1/Q$ they agree as above.
  Nine faults left in one at a time failed the library's check, eight by 0.65 to 1.2
  where $1/Q$ takes part and the ninth, in what the block and the products share, by
  making both 0.52 from symmetric; five in the kernels failed the bit-for-bit test. **On the
  cards** (gauss's and noether's GTX 1080s, 2026-12-23, at 108861e): the library's fourteen
  card tests pass on both through CUDA and through OpenCL, the products with a change of
  every node's $1/Q$ and the block with its five parameters a node among them; no product
  or column for $Q$ has been timed. The host's chain rule runs on one thread and
  keeps the last node's medium, so a layered model pays
  nothing and a model whose every node differs, as after an iteration for $Q$, about
  1.4 µs a node for the losses beside 0.7 µs for the speeds (two seconds a million nodes,
  a cloud core): not timed in a large inversion. **The page's FWI tab offers both as
  unknowns where the model attenuates** (fixed 2026-12-22; before, its Invert for boxes were
  vp, vs and ρ, so a tick there wrote `parameters` without $Q$, and with $Q$ alone the view
  found no parameter to show and threw): `qp` and `qs` boxes and step factors
  (`data-loss`), shown where the model attenuates or the TOML holds them already, so they
  can be taken out; the inversion panel pictures 1/Qp and 1/Qs (`view::Pictures`, 1/Q 0
  where a model loses nothing, so a start that attenuates against an elastic truth, or the
  other way round, pictures), and its Download gives Q, as model files and `Model::write`
  have it. The bounds `qp_range` and `qs_range` stay in the TOML: their `inf` has no JSON,
  and a number field can't hold it. (8) **In the report** the section on attenuation has the subsection
  "The quality factors as unknowns", from the two values of `verification/identities` above
  and the experiment `attenuation/born-quality` (the module's three studies, about half an
  hour on four cores). **The module's file lies outside `studies/analytic_inversion/` on
  purpose** (`#[path]` in `attenuating.rs`): `born-inversion` and `born-inversion-elastic`
  depend on that directory, an hour and a half of data, and a change to the quality
  factors' study leaves them current; `born-inversion`'s command skips the module
  (`--skip quality`). `attenuation/gradient-cards` gained the two files a gradient with $Q$
  now writes, nine where it had seven. (9) **On the cards** (gauss's and noether's GTX
  1080s, 2026-12-18):
  the library's fourteen card tests pass on both through CUDA and through OpenCL at this
  code, and the tutorial's gradient with $Q$ is the same nine files from gauss's CPU and
  by both routes, the two for $1/Q$ among them, each route within half a second of
  2026-12-14's time (103.0 s on the CPU, 29.8 and 28.0 s on the card). An inversion for
  $Q$ hasn't run on a card beyond the kernels' tests on the host.

- **Gradients and the Hessian with attenuation** (`Adjoint::keeping`, `correlate_relaxed`,
  `relaxed_to_nodes`, `MaterialChange::add_relaxed_stress`, `Column::relaxed`; on a GPU the
  kernels `keep`, `impulse`, `correlate_relaxed`, `scatter_relaxed`, `loss_change`,
  `accumulate`, `scatter_relaxed_at`, `correlate_relaxed_at`; the log's "Gradients and the
  Hessian in a medium that attenuates", 2026-12-14). The adjoint, gradients, inversions, the
  Born run, the Hessian's products and its entries between nodes take a model with `qp` or
  `qs`, the quality factors held, on the CPU and on a device with the CPU's bits; each is
  as exact as its elastic twin (the baselines below). What the code doesn't show: (1) **the
  filter is on the adjoint side.** A forward strain rate through a relaxation, summed
  against the adjoint strain, is the plain strain rate summed against what the adjoint
  run's own relaxations have made of its strain, which its stress update keeps (`Relaxed`:
  twelve arrays, the six strains through $R$ and through $\partial R/\partial s$, $s =
  1/Q$). So the way back needs no memory of the forward run, and the adjoint step is taken
  in two halves round the correlations (the `relaxes` branches of `replay::gradient_step`
  and `product_step`); the elastic branches must stay the order they were, bit for bit.
  (2) **A pressure residual enters as a strain the relaxations take** (`Solver::add_strain`,
  the kernel `impulse`): as a stress alone it goes through the unrelaxed modulus only, and
  the dot-product test came out at $3 \times 10^{-4}$ to $3 \times 10^{-3}$. (3) **Under a
  free surface the forward run's $\partial_z v_z$ is the one its step noted**
  (`Simulation::step_noting`, a plane beside each replayed velocity; `noted` on a device),
  since $\sigma_{zz} = 0$ fixes it through the memory: taken from the velocities the
  gradient was 10% off. A Born run's sources there are held the same way
  (`Solver::hold_surface`). (4) **The chain rule has more in it** (`relaxed_to_nodes`,
  `Mechanisms::sensitivity` and `curvature`, in double precision): the model's moduli are
  those at the reference frequency, and with $Q_p$ held the bulk modulus's own $Q$ follows
  $v_p$ and $v_s$, so $\kappa_U$ and its $1/Q$ both move; between nodes a shear modulus's
  $1/Q$ is a mean weighted by compliance, which moves with a node's $\mu$ wherever the
  four nodes lose differently. **Layers alone never exercise that last term in a
  horizontal plane** (the four nodes round an xy position share a depth): a kernel without
  it passed every layered case, so the device tests have a sphere of its own $Q$
  (`attenuating_cases` in `cuda.rs`) whose edge runs between the nodes the block is tested
  on. A new test model with $Q$ needs $Q$ to change sideways. (5) **Checkpoints only**
  (the note below, point 5): a checkpoint holds six arrays more a mechanism, so the default
  interval is $\lceil\sqrt{(3 + 2L)N}\rceil$ (`checkpoint_interval`), and the memory plan
  stays exact with $Q$, on the CPU and on a device (`counts_what_a_gradient_run_allocates`,
  `a_plan_counts_what_a_gradient_holds_on_the_device`). (6) **Every shot of an inversion
  steps one medium**: the band $Q$ is held over and the reference frequency are the whole
  survey's (`Config::attenuation_band`, pinned by `Config::shot`), whatever a shot's own
  wavelet, which also changes `run --shots` for shots with different wavelets. A worker is
  sent $1/Q$ with the model (protocol version 4; 5 since it sends the gradient for $1/Q$
  back), and the $v_p$ bound follows the unrelaxed speed. (7) **The Hessian between nodes has a term with no elastic counterpart**: the
  gradient's sums themselves change with the model, through $1/Q$ of the relaxations the
  adjoint strain went through (`Lossy::curved`, `Column::relaxed`; left out, the block is
  $5.6 \times 10^{-3}$ off). An unscaled block is dominated by a node next to a receiver
  and by $\rho$: scale by the Gauss–Newton diagonal to test it. The products' check with
  $Q$ is bounded at $8 \times 10^{-5}$, since two of its terms are worth $1.5 \times
  10^{-4}$ and would pass the elastic check's $5 \times 10^{-4}$. (8) **On a GPU each kernel takes only the arrays it reads**
  (`ARRAYS_<kernel>` in `kernels.cu`, `Kernel::families` in `cuda.rs`; since 2026-12-27):
  OpenCL promises a kernel 1024 bytes of parameters, and when every kernel took all 71
  arrays they came to 896. What a run's relaxations keep is one array of twelve values a
  padded node (`kept`), another run's step is `stepped`, and a model change's share
  `moved`, from then; the largest kernel, `keep`, now takes 37 arrays, 624 bytes. When `Relaxation::update`, `Solver::add_strain`, `at_once`,
  `take_strain`, `hold_surface`, `gradient::correlate_relaxed` and `correlate_relaxed_at`,
  `born::add_relaxed_stress`, `add_relaxed_stress_at`, `add_loss_change` or `curved_loss`
  change, the kernels must follow, operation for operation, and so must `curved` in
  `cuda/replay.rs`, which makes `Lossy::curved` on the host from the rows a device kept as
  `Correlator::keep` and `adjoint_stresses` make it on the CPU. The tests
  `…_bit_for_bit_in_media_that_attenuate` in `cuda.rs` catch a miss without a GPU, and
  through PoCL the OpenCL build's; nineteen deliberate faults each failed one. (9) **Run
  the elastic twin of every test with $Q$ before committing**, and the whole suite with
  `--no-fail-fast`: a change for $Q$ once made every elastic product panic (an index into
  planes that only a medium with $Q$ notes), which the tests with $Q$ couldn't see, and
  cargo stops at the first failing binary otherwise. (10) **In the report** the section on
  attenuation has a subsection on these, whose numbers are the physics tests' own: each
  check with $Q$ leaves the elastic tables alone and records its worst as a value of
  `verification/identities` ending in `_with_q`, so that experiment is the one to rerun
  after a change here. `verification/gpu`'s card tests take the cases with $Q$, and
  `attenuation/gradient-cards` makes the tutorial's gradient as it is and with $Q_p = 80$,
  $Q_s = 40$ by the CPU, CUDA and OpenCL; both run on the host of a machine with a card,
  and the second borrows the first's `gpu.py compare`, which now wants every GPU run,
  a gradient's too, to name the device that stepped it (`stepped_by`). (11) **On the
  cards** (gauss's and noether's GTX 1080s, 2026-12-14): the library's fourteen card tests
  pass on both, through CUDA and through OpenCL, the cases with $Q$ and the sphere among
  them; the tutorial's gradient with $Q$ is the same seven files from gauss's CPU and by
  both routes; with three mechanisms it takes 1.45 times the elastic gradient's time on
  the CPU (102.6 against 70.7 s) and 1.71–1.84 times on the card (29.3 against 17.1 s
  through CUDA, 27.6 against 15.0 s through OpenCL, a card's opening included), with 1.42
  times the memory on the host and 1.70 times on the device (3.28 against 1.93 GiB), its
  checkpoints 88 steps apart against 51. So the card makes a gradient with $Q$ 3.5–3.7
  times faster than gauss's twelve threads, an elastic one 4.1–4.7 times. The CPU's
  gradient pays less for $Q$ than its forward run does (1.66 that evening); why wasn't
  traced. (12) **Against theory** (`studies/analytic_inversion/attenuating.rs`; the log's
  "An inversion in a medium that attenuates, against Born's solution", 2026-12-15): in a
  full space with $Q_p = 40$ and $Q_s = 25$ the solver's gradient is Born's sensitivity of
  the visco-elastic medium to 0.01%, that sensitivity built a frequency at a time from
  Stokes's solution with complex speeds and the moduli's change by differences, with none
  of the adjoint's machinery; the Gauss–Newton products are $J^T J$'s to
  $1.9$–$3.9 \times 10^{-5}$; and an inversion follows the analytic Gauss–Newton solution
  as the elastic one does (on 125 unknowns 8.1% from the truth after eight iterations,
  elastic 8.6%). The loss leaves $J^T J$ 0.2–0.3 of its elastic eigenvalues. The same data
  inverted by a model without loss have a residual thirty times the target's signal,
  theory's answer to it is a model 61 times the truth's size, and with every node free the
  misfit still falls by 97%: a misfit that falls proves nothing where the operator lacks
  the loss. **Don't give a test medium $Q_p = 2 Q_s$ where $v_s$ will change**: with
  $v_p/v_s = \sqrt 3$ the bulk modulus's $1/Q$ is then 0.004 and would be negative from
  +7% in $v_s$, where `Mechanisms::unrelaxed` holds it at zero, a kink in what the model
  depends on (the study takes 40 and 25). A sum over frequencies takes a wavelet from
  $t = 0$ (the forward note's point 8), so the study's wavelet is centred at $1.6/f_0$.
  **In the report** it is the subsection "An inversion against Born's solution" of the
  section on attenuation, from two experiments: `attenuation/born-inversion` (the four
  studies with $Q$, 66 minutes on four cores) and `attenuation/born-inversion-elastic`
  (`attenuating::lossless::`: the medium without loss stepped by the same operator, with
  the same wavelet and record, so that the loss is all that differs; 33 minutes). The
  study's three bodies write through a `Record` whose prefix keeps the surveys' keys
  apart (`mismatch_` for the model without loss), and the pictures' `.npy` planes go to
  `VIBE_RATIONS_REPORT_RAW`. Both experiments depend on `studies/analytic_inversion.rs`,
  its module and `tests/common`, so a change to the elastic study's file makes an hour
  and a half of data stale: change it on purpose, in one commit, then rerun both.
  (13) **Since then:** $Q$ as an unknown of the inversion, from the five sums for $1/Q$
  the gradient already made (`Losses`), with the Born run, the products and the block
  between nodes for a change of it: the note above. **Not done:** what a product of the
  Hessian with $Q$ costs beside an elastic one.

- **Misfits against cycle skipping** (`misfit = "envelope"`, `"wasserstein"`, `"awi"`;
  `src/misfit.rs`, `src/fft.rs`; the log's "Marmousi2: remedies for cycle skipping at long
  offsets", 2026-12-13). Each is a function of the samples with its exact derivative, on the
  host beside the others, so a card or a worker changes nothing, and every existing misfit
  takes the code it took. What the code doesn't show: (1) **the FFT's twiddles come from
  `maths::sin_cos`**, so an envelope or a filter is the same bits on every machine; a new
  transform must take them so too. (2) The envelope is $\sqrt{s^2 + (Hs)^2 + \epsilon^2}$
  with $\epsilon$ 1e-3 of the largest observed envelope (`ENVELOPE_EPSILON`), so its
  derivative stays finite where a trace is silent. (3) **Transport needs positive masses of
  equal total**: each trace's positive and negative parts are made positive by a softplus over
  2e-3 of the largest observed sample (`WASSERSTEIN_SMOOTHING`) and scaled to unit mass, then
  W₂² is exact for masses constant over each sample (the quantile functions are piecewise
  linear). The softplus is what makes it smooth, and its scale is that small a change of a
  trace: the inversion's finite-difference check of it is 6.3e-2 at h = 2e-2 and 1.3e-4 only
  at 5e-4, and a trace's own needs h = 1e-4, where the other misfits' sit at 1e-2. Read a
  loose check of it as rough, not wrong, but a sign or a factor would still show. (4)
  **AWI's filter is the normal equations' solution with white noise 1e-3 of the synthetic's
  energy** (`AWI_WHITE_NOISE`), relative so that the misfit doesn't depend on the traces'
  amplitude (a test scales one by 3), solved by Levinson's recursion, O(L²) for L lags
  (`max_shift` of 1 s at 2 ms is 1001), twice a trace with the adjoint's. A silent
  synthetic, or a filter of nothing, gets the largest misfit there is, all at the longest
  lag, and no gradient. (5) Delayed by up to two periods
  (5 Hz, 0–0.4 s), a Ricker's W₂ and AWI misfits rise all the way where L2 turns over a period
  off (`the_transport_and_matching_filters_skip_no_cycle`); the envelope's isn't tested so, as
  an envelope only widens the basin by the wavelet's length. (6) **On the long-offset
  Marmousi2 survey none of them beat L2** (the log's 2026-12-13 entry): in 3D ten iterations
  of the envelope or W₂ moved no depth band's error by more than 3% and the L2 after them
  ended no better than L2 alone, and AWI's turned vp away below 750 m from the 1 km start; what helped works on
  traveltimes (`misfit = "traveltime"` first, or a start from first-arrival tomography). The
  same survey cut to 2D (`long_offset_2d`, an hour a variant) ranked those runs as 3D did
  but moved the model five to ten times as far and promised gains 3D didn't give: use a 2D
  screen to drop variants, not to size what one will do. (7) **Check a record against the
  slowest wave it is meant to carry across the spread**, the Ricker's delay ($1.2/f_0$) and
  tail included: that survey's 7 s hold the diving P wave at every offset but a diving S
  wave only within 2–4 km (11.9 s across 16 km under the soft seabed; the log's "How long
  the record is", `docs/analysis/long_offset_record.py`), so its long offsets tested P
  alone. Rerun in 2D with 14 s, every verdict held and every run ended a little worse.
  (8) **A known failure to test them on**: the plain L2 baselines of Alfarhan et al. (2026),
  acoustic, on the original Marmousi and the Overthrust in 2D and 3D (`examples/marmousi-l2`,
  `examples/overthrust-l2`; the log's 2026-12-22 entry), fit the data and move $v_p$ away
  from the truth, as the paper's do. On the 2D Overthrust the error ends at the paper's 0.213.
  At 431 s an iteration on gauss's CPU, that one is the cheapest test of a misfit here.

- **Gradients on a GPU rebuilt from the band** (`gradient --gpu --reconstruct`; `[inversion]
  reconstruct = true` with `invert --gpu`, `--cpu` or `--worker`; `cuda::gradient_with`,
  `GpuSolver::step_back`, `rebuild` in `cuda/replay.rs`; the log's "Gradients on a GPU rebuilt
  from the band", 2026-12-10). The CPU's rebuild on the card, its rebuilt gradient bit for bit.
  Things that matter: (1) **the same segments as the CPU's** (`reconstruction_segment` from the
  same sizes): the drift depends on where each segment starts from an exact checkpoint.
  (2) `GpuSolver::step_back` is `Solver::step_back_with` in its order, the kernels' `sign` -1
  and `layers` 0, the sources withdrawn by `inject` with `negate` (once the spare `pad` of
  `Args`), the band put back by the `place` kernel (stresses, then velocities) and saved by
  `gather`, through a `DeviceBand` of where each value is read from. When `step_back_with`,
  `Band` or a step's order changes, it must follow
  (`a_rebuilt_gradient_on_the_kernels_is_the_solvers_bit_for_bit` catches a miss without a
  GPU; a withdrawal with the wrong sign failed it). (3) The band's records stay on the host
  with the checkpoints, a record crossing each way a step (29 MiB for whole Marmousi2,
  synchronous), so the card holds one copy of the velocities where a replay holds a
  segment's: whole Marmousi2 at 25 m 5.77 GiB against 23.2 (`Plan::gpu_reconstruct_bytes`,
  `plan --json`'s `memory.gradient.gpu_reconstruct_device`, checked byte for byte against
  `cuda::Counting`). **On the cards** (gauss's and noether's GTX 1080s, 2026-12-13): the
  tests pass through CUDA and OpenCL; Marmousi2's central gradient rebuilt on gauss's CPU,
  through CUDA and through OpenCL is the same files; the rebuild takes 1.22 times the
  replay's time (33.8 against 27.8 s) for 0.30 times its card memory, and whole Marmousi2's
  took 5 min 20 s with 6.0 GiB on the card, which holds about 137 MiB over the plan (the
  driver's context). A replay too large for the card once ran its forward pass for a minute
  before the correlations refused it; `room_after_forward` now refuses it before it steps
  and names the rebuild (`a_gradient_too_large_for_the_card_is_refused_before_it_steps`). (4) **`[inversion] reconstruct` is an
  `Option`**: left out, an inversion alone on the CPU rebuilds and one on a card or spread
  over workers replays (`InversionConfig::reconstructs`); `true` or `false` holds for every
  worker, and the worker protocol (version 3) sends the strategy with each gradient job.
  (5) The Hessian's products replay checkpoints whatever it says (their symmetry, below); its
  probes are gradient runs and go as the shots' do (`shots::gradient_here`; until 2026-12-22
  a card's replayed whatever it said, so with `reconstruct = true` written and
  `hessian_probes` its preconditioner wasn't the CPU's bits, and the plan held the card to a
  replay's memory); a GPU doesn't rebuild inside a surface, and a model that attenuates is refused by
  the rebuild alone (a step back has no mechanisms' memory to undo; its gradients replay). The page's Plan tab
  still takes a GPU's gradients and inversions as replayed (`web/src/settings.rs`).

- **A run split into slabs** (`src/slabs.rs`, `run --slabs N`; the log's "Splitting a run
  into slabs", 2026-12-10). The first step to splitting one model over GPUs or machines: slabs
  along x, each a `Solver::slab` over its nodes alone, stepped as threads of one process, the
  undivided run's state after every step and its traces bit for bit (unit tests in
  `slabs.rs`, `run_in_slabs_writes_what_run_writes`). What keeps it so: (1) after the
  velocities' half `step_velocity_with` the slabs swap vx, vy, vz, after the stresses'
  `step_stress_with` σxx, σxy, σxz, L planes each way: the fields each update differentiates
  along x. **When an update gains an x-derivative of another field, or a pass between the
  halves reads across a cut, the swaps must follow**; the tests catch a miss at the first
  step. (2) The sponge damps the velocities after their swap, so their halo is stale until the
  next one, which comes before anything reads it. (3) A slab's material comes from its window
  and the next slab's first plane (`Material::of_first`); the layers' profiles and the
  sponge's factors depend only on the depth into a layer, so a slab's are the whole's. (4)
  Interpolation shortens near a grid's end, so near a cut a slab's own weights aren't the
  whole's: receivers read with the whole grid's (`Sampling`, which holds the point-weight
  functions the solver delegates to), each term from its slab (`PointOp::weigh`); sources
  must lie L nodes from a cut, and the cuts move to keep them so. (5) Attenuation's
  mechanisms are stepped node by node, so their memory needs no swap; their shear relaxation
  between nodes takes the next plane in `Material::of_first` with the moduli (LOH.3 in three
  slabs bit for bit). Not yet: snapshots,
  sources across a cut, gradients, the GPU, a memory plan, other machines. In one process it
  is slower (three slabs of `layered.toml` 43% on four threads, 39% on one; the swaps 6%),
  most likely the shorter rows, x being the fastest axis.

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
- **Import run.json… makes a machine of its own** (M6 B2, 2026-12-10; the `web-app`
  skill). The Plan tab takes the speed a run's `run.json`, `gradient.json` or
  `inversion.json` records as a new profile, `measured` ("Measured (run.json, 4 threads)"),
  **not as the chosen machine's speed recalibrated**: a built-in profile's name and source
  cite the runs its figures came from (README, the research log), so a speed from
  elsewhere under its name would make it mean two things, and a file names no machine
  (nothing in it may: the repository and the answers pasted from it are public), so the
  page can't tell which profile it was; a profile of its own is also how "This browser"
  is timed. It is read as a run server reads its runs' (`machine::Ran::parse`, public for
  this), so the page and `/api/info` take the same from a file, and told apart by fields,
  not by name. Refusals say why in words, each pinned by a test: not JSON (a file cut
  short), no fields, none of the three files', no `mcells_per_second` (a version before
  speeds were recorded, or an inversion stopped before it timed anything), 0 (a run too
  short to time) or less, a speed outside 0.1–10⁵ Mcell/s or an odd order (the stored
  speeds' `believable` rule), no threads, a speed without what it is of, or a 2D run's
  (the note below). One is kept at
  a time, in localStorage as the browser's speeds are (`vibe-rations.imported`), and read
  back through the same checks, so an edited or older record is as good as none. Its
  button is 44 px whatever the pointer (WCAG 2.5.5), a `<button>` opening the hidden file
  input as Open files… does, so Tab reaches it. In Playwright, a file dialog listened for
  just before the key that opens it was missed once beside another test file (a minute's
  wait): listen from before the page loads.
- **The Plan tab plans for the run server on its own machine** (M6 B2, 2026-12-10; the
  `web-app` skill). On a page a run server served, `settings::server_profiles` makes
  profiles of what `GET /api/info` says (the note below): its CPU (`this-server`: threads,
  cores, memory available) and each GPU once (`this-server-gpu-N`; CUDA and OpenCL each list
  an NVIDIA card, so a card is its name, with the drivers that list it), and the page offers
  only the GPU choices those drivers allow, disabled with a title saying why (hidden, the
  choice a saved plan made would vanish unexplained). **A speed is the server's runs of the
  work chosen on that device at the newest's order**, the slowest to the fastest of them:
  the order because speed depends on it (order 4's 220 Mcell/s taken as order 8's would time
  a run 27% short); the extremes, not a mean, so that `estimate_time`'s range holds
  each run measured; **3D runs' only** (`Timed::is_3d`, fixed 2026-12-10), as this browser's
  own are: explosion-2d.toml's 13.2 Mcell/s timed explosion.toml at 28 s on a run server
  where it stepped in 5.2 s (70.7 Mcell/s), its rows too short to keep threads busy, so a
  2D run times nothing and a 2D run's file isn't imported, and a 2D plan is timed by 3D
  speeds as `estimate_time` caps them. Grid size otherwise and threads aren't matched, as
  no profile has them. With no
  gradient finished, a gradient is timed by the device's forward runs (`run.json`'s speed is
  forward runs' whatever the kind, crate::speed), saying so. **With no run on a device the
  speed is a guess**: the nearest built-in profile's (an Apple laptop's on macOS on ARM, the
  dev container's on other ARM, else the workstation's; the consumer GPU's, Apple's for a
  card without doubles), the name says "(not timed)" and the time's notes say what it is
  timed as, in words: a number that looks measured and isn't would be trusted. **The page
  asks `/api/info` again when a run or inversion it follows there stops** (fixed
  2026-12-11; `askServerInfo` in app.js, the latest asked kept): it asked only when it
  planned a configuration, so the Plan tab said "(not timed)" after the server's first run
  until a reload. The server lists a finished run's speed before its status says done, an
  inversion's too (it listed it just after), so the answer to that request has it. Names are
  short (`short_cpu`, `short_gpu`: marks, brands, clock and core counts out, Apple's maker
  kept, ARM's numbers whole) and the machine's words are cut (…) to the select by
  measurement (`plan.js`'s `shown`), not by a count of letters: a select's width runs from
  264 px (a 320 px phone) to 408, and the fonts differ (CI's DejaVu Sans is wider than this
  container's Inter). The tests measure against what a select shows, its width less 36
  px (they took 28, which passed names 1–8 px too wide, fixed 2026-12-11); so measured, the
  consumer GPU's name, "… (GTX 1080 class, 8 GiB)", 275 px in DejaVu Sans, was clipped on a
  phone (268 px shown), and is now "… (GTX 1080, 8 GiB)" (236). Not fixed: a 900–1099 px
  window's select shows 252 px, which three built-in names pass in DejaVu Sans (the Apple
  laptop's 266, the dev container's 262, the Apple laptop's GPU 253); the Plan tab's tests
  open phones and 1280 px, and check the run server's names in 1000 px.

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

- **Attenuation** (`qp`, `qs` in the model, `[attenuation]`; `src/attenuation.rs`,
  `Relaxation` in `src/solver.rs`, `relax` in `src/cuda/kernels.cu`; the log's "Attenuation:
  a visco-elastic medium", 2026-12-09; the report's section "A medium that attenuates"). A
  generalised standard linear solid, on the CPU and the GPU's kernels (this note is the
  forward run's; gradients and the Hessian with $Q$ have the note "Gradients and the Hessian
  with attenuation"); a model without `qp` or `qs` takes the code it
  took, bit for bit, and must keep doing so. What the code doesn't show: (1) **the
  mechanisms' step is the layers' recursion with the trapezoid's coefficients**
  ($b = (2 - \omega \Delta t)/(2 + \omega \Delta t)$, not $e^{-\omega \Delta t}$, and a gain
  $k$ on the strain rate itself): the stepped modulus is then exactly the mechanisms' at
  $(2/\Delta t)\tan(\omega \Delta t/2)$ (`attenuation::stepped_frequency`), and with the
  time error removed a trace's frequency $f$ meets the moduli at $f/\sqrt{1 - (\pi f \Delta
  t)^2}$. A closed form must take the moduli there (`tests/common/attenuating.rs`,
  `Medium::of`): at the traces' own frequencies the explosion's misfit is four times
  larger, which looks like a fault and isn't. The layers' own form (the memory at the
  step's end) would be first order in $\Delta t$. (2) **Bulk and shear relax apart**, the
  memory on strain rates after the layers' correction (dilatation, two deviators, three
  shears: six arrays a mechanism, on the grid without its halo, one mechanism after
  another). A relaxation then commutes with its modulus, which is what a 1D prototype
  needed for the adjoint to be the same step run backwards; don't trade it for memory on
  stresses. (3) **A weight is a cubic in $1/Q$** with one set of coefficients for the model
  (`Mechanisms::new`, one least squares for every $Q$ from `MIN_Q` = 5 up), so a node stores
  $1/Q$ of each modulus (five padded arrays: bulk and shear at the nodes, shear at the three
  shear positions, weighted by compliance as the harmonic mean of $\mu$ is) and nothing per
  mechanism but memory. One shape scaled by $1/Q$ was 10–13% off in $Q$ at $Q$ of 100–1000.
  Mechanisms closer than about 3.2 times apart get a negative weight, which amplifies:
  refused. At a band-limited interface $1/Q$ is the layers' mean weighted by compliance,
  kept within the layers' own values. (4) The model's speeds are those at
  `reference_frequency`; **$\Delta t$, `pml_vp_max` and the plan's `vp_max` follow the
  unrelaxed speeds**, a few percent faster, so a run with $Q$ has a shorter step than the
  same model without. (5) **It steps forward only**: `update_stress` asserts it, since a
  step back would grow the memory as $e^{\omega t}$, so gradients with $Q$ replay
  checkpoints (a `State` holds the memory) and never rebuild: `--reconstruct`, `--surface`
  and `reconstruct = true` are refused in words (`attenuation::not_rebuilt`), on the CPU and
  on a device, and the plan leaves the rebuilt ways out. (6) **On a GPU the stress
  update is another kernel** (`Kernel::Relax`), so `stress` is the tokens it was; the two
  share the derivatives and the layers through `DERIVATIVES_OF_VELOCITY`. When
  `Relaxation::update`, `relax` or `cubic` in `solver.rs` change, `relax` in `kernels.cu`
  must follow, operation for operation (the CPU's `Separate` arithmetic: every product and
  sum rounded by itself); `the_kernels_step_a_medium_that_attenuates_as_the_solver_bit_for_bit`
  catches a miss without a GPU, and through PoCL the OpenCL build's (below). A third is
  written out in the kernels (`THIRD`), so that no compiler divides. `Args` gained the five
  arrays of $1/Q$ and the six of memory after `lit`, and `mechanisms`, `qb`, `qa`, `qk`; the
  layout kernel now sends back `qk[2]`, the last member. (7) Memory: `Plan::relaxing`,
  `Plan::losses` and, on a device, `gpu_bytes`; the plan stays exact
  (`counts_what_a_run_allocates`, `a_plan_counts_what_the_device_holds`). Three mechanisms:
  2.0 times the time and 1.95 times the memory on $120^3$ nodes. (8) Testing it taught two
  things. A sum over frequencies takes a wavelet from $t = 0$, and the default Ricker starts
  at $1.9 \times 10^{-5}$ of its peak, which floored the sums' own check at $1.2 \times
  10^{-5}$: those tests delay it by $1.6/f_0$ or more. And the plane-wave records' 0.08% is
  the reflection off the layer above the plane of sources, the same without $Q$. (9)
  **LOH.3** (`examples/loh3.toml`, `examples/loh3/compare.py`): its two references, both for
  an exactly constant $Q$, differ by 4% in amplitude (the organisers' file is 0.96–0.98 of
  Axitra's), so read no envelope misfit below that against either as the solver's.
  Against Axitra the 50 m grid is at 1.6–2.5% (envelope) and 1.2–1.6% (phase), the 33 m
  grid at 1.4–1.7% and 0.9–1.1%, the L2 misfit falling as the spacing (first order, as
  LOH.1's); five mechanisms for three take 0.2–0.4 off the envelope's. Axitra gives a constant-$Q$ medium's speeds at 1 Hz (hard-coded), the test at
  2.5 Hz: `compare.py` takes them down by Kjartansson's $f^\gamma$. The example's moment rate
  has LOH.1's spread of 0.06 s, not the test's 0.05 s, which the 50 m grid samples with 3.5
  points and warns about; the references are a spike's response, convolved with either.
  `compare.py` borrows the reader and the misfits of `report/experiments/benchmarks/loh1.py`.
  `examples/loh1/axitra.sh`, which builds Axitra, is LOH.1's: the report's experiment
  `benchmarks/loh1-axitra` runs it too. (10) **On the cards** (gauss's and noether's GTX
  1080s, 2026-12-11): through CUDA and through OpenCL LOH.3 writes the files four cloud
  cores wrote, and a small attenuating run the same bytes there, on gauss's CPU and on
  noether's; LOH.3 steps at 394–413 Mcells/s against LOH.1's 651–682 on the same grid, so
  a card pays 1.6–1.7 times an elastic run's time where the CPU pays 2.0; and `relax`
  takes 40 registers a thread, as `velocity` does, with three mechanisms or five.
  (11) **In the report** (its section "A medium that attenuates",
  `report/sections/attenuation.tex`, and the experiments `attenuation/*`, 2026-12-12).
  `full-space` and `plane-waves` are quick (`studies/report_attenuation.rs`); `loh3` runs
  the 100, 66.7 and 50 m grids and five mechanisms (16 minutes on four cores), `loh3-narrow`
  the test's own source; `loh3-fine` the 33.3 and 25 m grids (9.7 GiB, 73 minutes on
  gauss's twelve threads); `loh3-axitra` only reads the committed traces of `loh3` and `loh3-fine`
  (`solver = false`), so it goes stale when either is rerun: run it last; `cards` runs on
  the host of a machine with a card, as `verification/gpu` does, whose `gpu.py compare` it
  borrows. What they added to the above: on five grids the L2 misfit to Axitra falls as the
  spacing to the powers 1.09, 0.90 and 0.94 (21.4, 13.7 and 13.3% at 100 m, 4.7, 4.0 and 3.6%
  at 25 m), while the envelope's stalls at 1.3–1.5% below 50 m, where five mechanisms on
  the 50 m grid already have 1.15% for the transverse part: a floor of the three-mechanism
  medium, not of the grid; with the test's own source (a spread of 0.05 s) on a
  100 m grid the envelope and phase misfits to the organisers' file are 7.4% and 3.7%,
  where the four codes of Kristeková et al. (2006) have 16–32% and 9–24%; on gauss the
  CPU pays 1.68 times an elastic update's time, not the 2.0 of four cloud cores on $120^3$
  nodes, so there a card pays what the CPU pays, 1.65–1.68; and the plane waves' $Q$,
  measured from the spectra of two records, is within 0.7% of the mechanisms' from 3 to
  26 Hz and means nothing outside (the window's leakage and round-off: 1 Hz read 72 for
  62). **A manifest's title is part of what an experiment is made from**: rewording
  one makes its data stale. The appendix sets a title on one line, so keep it short, with
  no long unbreakable word near its end (`loh3`'s first title ran 42 pt into the margin and
  cost a rerun). And three rows more in the introduction's table of results pushed it past
  the foot of its page without a warning in the log: look at that page after adding one.
  (12) **Not done:** the web page's Plan tab times a run that attenuates as an elastic one
  of as many steps (`estimate_time`: `layered.toml` with $Q_p = 80$, $Q_s = 40$ at 20–22 s
  on the workstation's profile, as without, 2026-12-20), where three mechanisms make a step
  1.7–2.0 times as long on a CPU and 1.6–1.7 times on a card (points 7, 10 and 11); its
  plan shows the `loss` line (it prints `Preview::summary`) and counts the mechanisms'
  memory, its Run choice greys out the two gradients that rebuild the forward wavefield,
  saying why (`offerModes`, since 2026-12-19), and its Settings form edits `qp`, `qs` and
  `[attenuation]` since 2026-12-17 (the note "The Settings form reaches what the
  configuration holds"). Gradients with $Q$ known, $Q$ as an unknown of the inversion,
  and the Born run, products and block between nodes for a change of it are the two
  notes above.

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

- **The Plan tab plans gradients and inversions on the GPU** (2026-12-09, written for M4 on 2026-12-03). The command
  builder (`web/src/settings.rs`) puts `--gpu`, `--gpu=cuda` or `--gpu=opencl` (`Gpu`, a
  target's `gpu`; a saved `true` reads as `auto`, plan.js reads a saved `ssh-gpu` place as
  SSH with any GPU) on gradient and invert lines as on run lines, and `--cpu` on
  `invert --gpu` when asked; it invents no hosts, so `--worker` is not offered. It falls
  back to the CPU, and says why, where main's code would refuse or not take the GPU: the dev
  container, CUDA on a Mac, a gradient or inversion on a Mac's GPU (no doubles), a gradient
  rebuilt backwards. `memory::Plan::gpu_gradient_bytes` counts what `cuda::gradient`
  allocates; `cuda::Counting` (tests only) counts every device allocation of `cuda::Host`, and
  the gradient's and the inversion's tests check the plan against it byte for byte (an
  inversion holds one shot's gradient at a time). A real card's context, compiled kernels and
  rounding of allocations, and what it reports free, can't be tested here. `estimate_time`
  takes a gradient on the card at 5.0–6.1 of its forward runs' time (`GPU_GRADIENT_RUNS`:
  the log's "Shots spread over workers and machines" and "Inversions on a GPU"), and
  `invert --gpu --cpu` as the shots fall greedily with the CPU 4 times slower
  (`shots::CPU_SLOWER`, now public); its tests contain the log's 5631 s (30 iterations),
  622.8 s and 491.4 s (3 iterations, with `--cpu`) for Marmousi2's central part. A profile
  without `doubles` (`apple-gpu`, the M1 Max's OpenCL figures) times gradients on its CPU.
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
- **One replay for the CPU and the GPU** (`src/replay.rs`, 2026-12-07, after a review of the
  code's quality). A gradient run and a Hessian product were written twice, once over the
  solver and once over the kernels, and the two had to be kept in the same order by hand for
  the bits to agree. Now `run_forward` and `run_back` hold the checkpoints and the segments'
  replays, and `gradient_step` and `product_step` the order of a step back; the CPU's
  `Correlator` and `ProductCorrelator` and the GPU's `Correlations` and
  `ProductCorrelations` only do each operation on their own arrays (slices on the CPU, a
  segment's slot on a card). A change to what a step back does goes into `replay.rs` once,
  then into each backend's operation. `hessian_block`'s gradient run on the CPU is the
  gradient's own replay, keeping the values at the positions (`gradient::replay`), as the
  GPU's already was. Rebuilding from the band or a surface (CPU only) keeps its own loops
  but takes the same step. Set-up state is read through methods: `Solver::grid()`, `dt()`,
  `model()` and the rest, and `Inversion::shots()`, `model()`, `history()`; an inversion is
  set up by `Inversion::from_config` or `Inversion::new`, given a `Compute` or a
  `Placement` with workers.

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
- **Dipping interfaces and MLAA** (`studies/staircase.rs`, `just staircase`; the log's
  "Dipping interfaces and MLAA", 2026-12-05). The maintainer's 2018 MLAA
  (<https://github.com/vehagn/mlaa>, `studies/staircase/mlaa.rs`) smooths a model given cell by
  cell where its edges slope. Measured in 2D against grids 8 times finer, it helps only
  dips below about 10°, whose steps ($1/\tan\theta$ cells) are a wavelength long or more and
  each diffract, and only without the 2018 code's limit of five cells a step: there it
  brings the stairs' error to the exact cell shares' (24% to 9% on 10 m, 5–12% to 3.3–3.5%
  on 5 m), where the limit leaves the stairs as they are. It changes nothing elsewhere, and
  on 5 m from 10° or at 45° makes things a little worse; on Marmousi2 sampled at the nodes it
  wins back a tenth of what cell averages give. So it is not in the solver: where the
  geometry is known the band-limited step is the best at every dip (28–78% below the stairs
  on 10 m, 31–46% below MLAA at shallow dips), and where a model is finer than the grid
  `extrude`'s averages are. **Spheres are still sampled at the nodes**: band-limiting
  their edge would cut a sphere's scattered-field error 2.5–13 times (the disk), which waits
  for the report's rerun. How to measure such things, learnt here: step every grid of a case
  at the finest one's time step with the time error kept, so time error is common; compare
  scattered fields (each run less the background on the same grid), so the direct wave's
  error drops out; and take the band-limited step as the fine reference, not cell shares,
  whose error depends on where the interface falls between the nodes and so converges
  unevenly (flat, against themselves at 1.25 m: 7.6, 2.2 and 1.4% at 10, 5 and 2.5 m).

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
- **Shots spread over workers and machines** (`src/shots.rs`, `invert --gpu --cpu`,
  `invert --worker "ssh noether vibe-rations worker --gpu"`, `vibe-rations worker`; the log's
  "Shots spread over workers and machines", 2026-11-30). Each worker is a thread that takes
  the next shot when it is free, and the results are folded in shot order, so a spread
  inversion is a single worker's bit for bit, however the shots fall; spread gradients
  replay checkpoints, as a card does, or all rebuild from the band with `reconstruct = true`
  written, so every worker's gradient is the same. A worker takes a shot only if the shots left, each planned to the earliest finish
  from the workers' last times (`Pace`, per kind: `gradient`, `forward`), give it one, so a
  slow CPU doesn't hold a round up; a pace carries over between kinds by the ratio on a
  worker that has run both, and an untimed CPU is taken as 4 times a device (`CPU_SLOWER`):
  without that, beside two GPUs it took a shot of the start and of the first line search
  before anything was timed and held both up (104 s against 26 s, 22 s against 5 s). A
  worker process talks a binary protocol over its standard input and output (`PROTOCOL`,
  checked in the greeting: build both ends from the same code); the misfit stays with the
  inversion, so the worker sends traces, takes residuals and returns the gradient in double
  precision; the model is sent only when it changes. The configuration goes as TOML
  (`Config::to_toml`), which must read back as written (`configurations_read_back_as_written`
  tries every example): a new configuration field needs `Serialize` and a name that
  round-trips. A failed job leaves a worker in step; a broken pipe ends it. The Hessian's
  products and probes stay on the inversion's own worker. With `--cpu` beside a card the
  CPU's pool has a thread fewer for each card, which its feeding thread needs. On Marmousi2's
  central part (5 shots, 3 iterations): gauss's GTX 1080 10:23, with gauss's CPU 8:11 (1.27
  times; the CPU takes one shot in five), with noether's GTX 1080 over ssh 6:04 (1.71 times;
  a shot there costs 0.5–0.8 s more, ssh carried 100 MB/s), every model the same file.
  **Bits across machines need one maths library** (`src/maths.rs`): glibc's `exp`, `sin`,
  `cos` differ by CPU (above), so set-up and misfits take them from the pure-Rust `libm`
  crate, whose only code by CPU is for operations IEEE rounds exactly (`sqrt`, `fma`, `rint`).
  `examples/layered.toml`'s files are now the same on gauss's CPU and card, noether's CPU and
  card and the cloud, and it costs nothing measurable (22.5 and 22.1 s against 21.6 and
  22.3 s in the cloud; 10:25 against 10:23 on gauss). Use `maths::exp` and the rest for any
  new transcendental function; `sqrt` and `powi` stay std's (exactly rounded, or plain
  products).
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
- **The Hessian on a GPU** (`cuda::born`, `cuda::hessian_product`, `cuda::hessian_block`,
  `src/cuda/hessian.rs`; the log's "The Hessian on a GPU", 2026-11-30). The CPU's three
  routes on the card, bit for bit: the Born run's sources enter through hooks in the step
  (`GpuSolver::step_with`: after the velocity update, before the mirror; after the stress
  update, before the sponge), `scatter_velocity` and `scatter_stress` spreading the model's
  change as `MaterialChange` does, free surface included; a product replays checkpoints with
  the forward and Born fields and both adjoint fields on the card; a block's gradient run
  keeps nine values a position a step there (`Keeper`) and each column's Born run reads them
  through `scatter_at` and `correlate_at`. When `MaterialChange`, `hessian::add_factors_change`,
  `Column` or `Block::assemble` change, the kernels and `cuda/hessian.rs` must follow
  (`the_hessian_on_the_kernels_is_the_solvers_bit_for_bit` and
  `the_hessian_between_nodes_on_the_kernels_is_the_solvers_bit_for_bit` catch a miss without a
  GPU; only the 2D case's solid surface exercises `scatter_at`'s surface branch). Double
  precision is required. The inversion's Gauss–Newton and full products and its probes follow
  `Compute::Device`. On noether's GTX 1080 the poster's 3D block took 227 s against 1751 s on
  gauss's twelve threads (7.7 times) and 2280 s on four cloud cores; the coarse one 42 s
  against 432 s; 2D 9 s against 22 s. **A CPU's bits depended on its machine's libm**: glibc
  picks FMA versions of `exp`, `sin` and `cos` where the CPU has FMA (gauss, the cloud) and
  not on noether's Ivy Bridge, which moved $\Delta t$'s last bit and everything after it
  ($10^{-13}$ of the Hessian, $3 \times 10^{-6}$ of the gradient). The GPU's host computes
  $\Delta t$, so a card gives its own host's bits. Since the shots were spread over machines
  the code takes those functions from `crate::maths` (below), so every machine gives the same
  bits and `GLIBC_TUNABLES` is no longer needed.
- **The GPU's kernels through OpenCL** (`run --gpu=opencl`, `gradient` and `invert`
  likewise, `src/cuda/opencl.rs`, 2026-11-30). For cards that aren't NVIDIA's, and NVIDIA's without CUDA's toolkit: the same
  kernels, the same `GpuSolver`, another `Device`. No second algorithm and no second source:
  `kernels.cu` words what CUDA C and OpenCL C say differently through a dozen macros
  (`KERNEL`, `F(q)`, `ARRAY(name)`, `FIELD(q)`, `GID(x)`, `GLOBAL`, `INLINE`), whose CUDA
  side expands to what was there before (NVRTC's assembly is unchanged byte for byte for
  nine of the eleven kernels; `inject` and `layout` reword their test for the one thread).
  Two things differ underneath. An OpenCL kernel may take no addresses inside a structure,
  so the arrays are parameters after the structure of numbers (since 2026-12-27 in every
  language, each kernel its own families: `Args::arrays`, `Args::numbers`); and an array is
  a buffer the driver names, so the "addresses" a `Device` hands out are those names and
  nothing may add to one. A kernel must be given all
  its parameters: an array a run hasn't got (no sponge, no sources yet) is an eight-byte
  buffer kept for that. **`#pragma OPENCL FP_CONTRACT OFF`** heads the source: NVIDIA's
  OpenCL compiler fuses by default (1.6 of 4 million values differed in a first trial), and
  with the pragma the results are the CPU's bit for bit. Words OpenCL C keeps for itself bit
  once (`half`): keep to plain names in the kernels. **Double precision is optional in
  OpenCL**, and a gradient's sums are doubles: where a device has none (`Device::doubles`)
  the source is compiled without `correlate` (`DOUBLES`), the structure's `volume` becomes
  two ints of the same size (`Wide`), and `gradient --gpu` refuses before it runs. A 64-bit
  integer is `long` in OpenCL C, which has no `long long`, and `long long` in CUDA C
  (`LONG`). **A new
  kernel** takes its arrays through the macros (`V(q)`, `E(q)`, `ARRAY(sums)`) and lists
  their families (`ARRAYS_<kernel>`, and `Kernel::families` to match); a new array goes
  into a family (`A_<name>` in `kernels.cu`, `Args` and `Args::push` in `cuda.rs`);
  `each_kernel_takes_the_arrays_the_source_lists` and the OpenCL tests catch a miss. One buffer is at most a quarter of the
  card's memory on NVIDIA's driver (2026 MiB of the GTX 1080's 8 GiB), which is why the
  arrays stay seventeen buffers and are not one. OpenCL tells a device's memory but not how
  much is free. `ocl-icd`, the OpenCL library on most Linux systems, answers "no platforms"
  to a thread that asks while another thread's first call is still finding them (it failed
  one of two tests run together): the listing is behind a lock. Without a GPU, test it on a
  CPU's driver: PoCL from PyPI's `pocl-binary-distribution` wheel, unpacked, an `.icd` file
  holding the path of its `libpocl`, and `OCL_ICD_VENDORS=<that file's directory>
  VIBE_RATIONS_OPENCL_REQUIRED=1 cargo test --release --lib cuda`; the tests take any device
  (`OpenCl::open_any`), `run --gpu=opencl` only a GPU unless `VIBE_RATIONS_OPENCL_DEVICE`
  names another (`portable` for PoCL). There `examples/layered.toml`'s files are the CPU's
  byte for byte, at a third of the CPU loops' speed. **On gauss's GTX 1080** (the log's "The
  GPU's kernels through OpenCL"): the files of four runs the same through OpenCL, CUDA and
  the CPU; 475–651 Mcells/s against CUDA's 446–661, so the same speed; but NVIDIA's OpenCL
  spins a CPU core while it waits (CPU time equal to wall time), which CUDA's blocking
  context doesn't, so `--gpu` alone prefers CUDA where the driver and NVRTC both are. A
  gradient of Marmousi2's central part takes 30.3 s through OpenCL and 31.5 s through CUDA
  against the CPU's 103.5 s, the same files from all three. **A driver may not keep the
  CPU's arithmetic**, so a device tests it when it opens (`OpenCl::probe`: a product into a
  sum, a sum of three, a denormal product, 32 quotients), `run.json`'s device line says what
  it found, and the tests ask for the CPU's bits only where `OpenCl::exact` holds. It caught
  NVIDIA's quotients, which OpenCL lets be 2.5 units in the last place off: the source is
  compiled with `-cl-fp32-correctly-rounded-divide-sqrt` where a device offers it, so a new
  division in the kernels is safe there. **On the
  M1 Max** (Apple's OpenCL 1.2, 2026-11-30) `layered.toml` steps at 682–700 Mcells/s against
  the CPU's 217–221, without spinning a core, but 22 of its 26 files differ, the traces by
  $2 \times 10^{-5}$ of the peak, and it has no double precision, so no gradients. The cause
  is not found: the compiler neither fuses nor reorders, `-cl-opt-disable`
  (`VIBE_RATIONS_OPENCL_OPTIONS`) writes the same traces, the free surface's division is not
  it, and the GPU's missing denormal numbers (the first differences, $10^{-45}$) don't
  explain $10^{-5}$. Next would be stepping the card beside the solver to the first node that
  differs. No AMD or Intel card has run it yet.
- **Marmousi2's 2D section grew slowly in its bottom layer** (found 2026-11-29 making
  `examples/marmousi2-2d.toml`; cured there with `pml_alpha_frequency = 5.0` after the M2
  review; the log's "Marmousi2's sections run long"). Run on past its 4 s with the layers' α at the source's 1.2 Hz (the default, α_max =
  π f₀), the field drained to 5e-4 of its peak by 20 s and then grew, doubling every 11 s at
  0.3 of the limit (17 s at the default 0.85, the transform on), always inside the bottom
  absorbing layer at x ≈ 1.0–1.4 km. The cause is the bottom layer's small α where the model
  varies *along* the layer, not across it (the review's runs to 60 s): with rigid walls it
  stayed bounded; with the model made constant along z inside the layer, still varying along
  x, it grew; homogeneous there, or with α at 5 Hz, it drained (to 1e-6 of its peak by 60 s).
  The side layers hold only by the sponge (`pml_sponge = 0`: the left one blew up from about
  7 s); the bottom one has none. α at 5 Hz moves the 4 s traces by 0.6% of their peak and
  absorbs about as well against a grid 380 nodes wider; `marmousi2_in_2d_drains_long_after_its_run`
  (`tests/examples.rs`, ignored, needs `just marmousi2`) pins it: 5.7e-9 m/s at 60 s, against
  3.8e-5 with the default. A larger α is the first thing to try when a field grows inside a
  layer the model varies along (the `debug-instability` skill). **The 3D section,
  `marmousi2-central.toml` (the transform on), also grows after its 4 s, but otherwise** (not
  fixed): linearly, from 2e-5 m/s at 4 s (2.5e-4 of its peak) to 2.6e-4 at 60 s, at the source
  in the water (x = 3000 m, a node above it), not in a layer. α at 5 Hz doesn't help (1.5e-4
  against 5.0e-5 at 30 s), and the late field depends on the record's length (3.5e-5 at 9 s in
  a 60 s run, 1.7e-5 in a 30 s one), which points at the transform's pre-warped source, whose
  tail may drive the fluid's zero-frequency modes; over the example's 4 s nothing shows.
- **Fused multiply-adds are an option, off** (`run --fma`, `VIBE_RATIONS_SIMD=fma`,
  `Kernels::Fma`, `simd::Arithmetic`; the log's "Fused multiply-adds as an option",
  2026-11-28). The rows are generic over the arithmetic: `Separate` (`a * b + c`) in the
  plain and AVX2 copies, which compile to what they were, and `Fused` (`mul_add`) in a third
  copy (x86-64 with AVX2 and FMA, 64-bit ARM always, WebAssembly never), picked only when
  asked. On gauss 2–3% faster on the CPU (109–116 to 111–118 Mcells/s) and 2% slower on the
  card, the traces $2 \times 10^{-5}$ of the peak from the default's after
  `layered.toml`, a gradient $10^{-7}$–$10^{-6}$; CPU-fused and GPU-fused are not the same
  bits either. Not worth the default: every other copy of the step gives the same bits.
  Write new arithmetic in the rows through `A::product_plus` where a product feeds a sum, and
  anything that must match a pass of the rows must take the solver's kernels
  (`Solver::strain_rate_at` does). On the M1 Max the fused copy is 6–7% faster (217–221 to
  232–235 Mcells/s).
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
- **The Hessian as a matrix between nodes** (`hessian::hessian_block`,
  `studies/hessian_matrix.rs`, `just hessian-matrix <name>`; the log's "The SEG 2018 poster's
  Hessian matrix", 2026-11-27). $H = G + B + B^T + L$ between chosen nodes from one forward,
  one adjoint and one Born run per column: $G = J^T W J$ from the Born traces' inner products
  (in double precision), $B$ from each Born run against the adjoint field kept at the nodes,
  $L$ local. Each part comes at its own scale, where a product returns their sum in single
  precision and buries a small second-order part under $G$; and it is cheaper (303 columns in
  32 s in 2D against 12–15 minutes by products, 46 minutes in 3D). `Block` is in ρ, λ, μ
  (`Block::velocities` converts); near the layers its entries mean as little as a product's.
  What replicating the maintainer's poster taught: (1) **the second-order part's diagonal is a
  cell's self-term**, the cell screening its own change: $S_{aa} = -3g_a/v_p$ for $v_p$
  (measured slopes $-2.13 \times 10^{-3}$ at 10 m, $-2.01$ at 2.5 m, against $-2.00$). It is
  the gradient times a constant, vanishes in the compliance $1/(\rho v_p^2)$, and grows as
  $1/h^2$ against $G_{aa}$ ($1/h^3$ in 3D), so a matrix picture's diagonal depends on the cell
  size. **Compare matrices on different grids as densities**: $g\,\Delta t/h^2$,
  $X_{ab}\,\Delta t/h^4$ between cells, $S_{aa}\,\Delta t/h^2$ for a cell with itself.
  (2) With layers that absorb, the poster's survey has a Hessian that is Gauss–Newton to 1%.
  The second-order part rivals $G$ only when the residual is large (a floor or a closed box
  that sends the wave back through the anomaly), and then $v^T H v$ along the true update is
  negative: a cheap sign of cycle skipping (one product), not a better step. (3) **In a closed
  box every entry depends on where the walls are** (the part between cells changed by 55–95%
  when a wall moved one cell), so check that the layers absorb before reading a Hessian: the
  2018 code's ten cells of C-PML updated two under its 16-point stencil and returned 29–43%
  of the direct wave. (4) At 10 Hz on 10 m cells the matrix is within 4–8% of the 2.5 m
  grid's, second order whatever the stencil (orders 4–16, the time step, the layers' width
  and a longer record each move it by under 1%); with a 32 Hz wavelet the same grid carries
  nothing above $v/2h$ (75 Hz for P, 50 Hz for S, inside the band), the residual is 170 times
  the converged one and the gradient and second-order part are numerical. (5) **Second
  differences of the misfit in one cell give the true diagonal with no adjoint code**: they
  settled the 2018 code's sign (its adjoint Hessian's $v_p$ diagonal was $-0.13$ to $-0.36$
  of the truth, its $H^2$ built from adjoint stress cancelling its $H^1$), and this solver's
  exact diagonal in the box matched them within 10% (median 3%), two whole columns at
  correlations of 0.998 and 0.999. Cut at 1 s, or given layers that absorb, the 2018 code's
  matrix was 5000–7000 times smaller and unrelated to the poster's: what a figure shows can
  be the boundary's. The 2018 code and the Gullfaks model are the maintainer's and stay out
  of this repository.
- **The step on a GPU** (`run --gpu`, `src/cuda.rs`, `src/cuda/`; the log's "The time step
  on a GPU", 2026-11-27). The whole step on an NVIDIA card, a thread a node, the CPU's results
  **bit for bit**: the kernels (`cuda/kernels.cu`) do each node's operations in the solver's
  order and are compiled without fused multiply-adds (`--fmad=false`), which is all that
  differs between the two's arithmetic. Keep it so: when `VelocityUpdate::row`,
  `StressUpdate::row`, the CPML's update, the mirrors, the sponge or `Solver::step_with`'s
  order changes, the kernels and `GpuSolver::step` must follow, and
  `the_kernels_step_as_the_solver_bit_for_bit` catches a miss without a GPU, since the
  kernels keep to what C and CUDA C++ share and `cuda::Host` runs them on the CPU (so no C++
  in them, and `-ffp-contract=off` for the C). Nothing is linked: NVRTC and the driver are
  opened at run time (`cuda/driver.rs`), so the dependencies stay pure Rust and a build needs
  no CUDA. `Args`, the numbers, is passed to every kernel by value
  and mirrored by hand in `cuda.rs`: eight-byte members first, an even number of four-byte
  ones, and the run checks the layout on the card before it steps; the arrays follow it. On gauss's GTX 1080: 446–664 Mcells/s against the CPU's 108–114 on
  the idle machine the same night (4.1–5.8 times), blocks of 32 × 4 × 4 the fastest, fused
  multiply-adds 2% slower (memory limits it, not arithmetic). **Registers decide what fits:**
  a block may hold 65,536 on that card, and a
  version whose threads climbed columns keeping what the $z$-derivatives read (csim's idea)
  needed 155 a thread against 36, would not launch in blocks of 512
  (`CUDA_ERROR_LAUNCH_OUT_OF_RESOURCES`), and was 4–7% slower at its best; a loop in a kernel
  keeps every argument in registers. Ask the assembler before believing a kernel is cheap
  (`nvcc -arch=sm_61 --fmad=false -DSTENCIL_L=4 -Xptxas -v -c src/cuda/kernels.cu`).
  The dev container sees no GPU (gauss's Docker has no NVIDIA runtime): build there, run the
  binary and the lib's test binary from the host (`VIBE_RATIONS_CUDA_REQUIRED=1` makes a
  missing card a failure). `run.json`'s `kernels` is then still the CPU's loops, which step
  nothing, and `device` says what did. **Gradients and inversions** (`gradient --gpu`,
  `invert --gpu`, `inversion::Compute`, `cuda/replay.rs`; 2026-11-28): the checkpointed
  replay with everything on the card but the checkpoints (on the host), bit for bit, three
  kernels more (`strain`, `correlate` in double precision, `copy`); the adjoint's residuals
  enter through `inject` with zeros skipped (`skip`), as `Adjoint` skips them, and the
  pressure residuals into the adjoint strain through `inject` with `which` 1. When
  `gradient::correlate`, `Solver::strain_rate`, `PressureResiduals::add` or `Adjoint`'s
  injections change, the kernels and `cuda/replay.rs` must follow; the order of a step back
  is `src/replay.rs`'s, shared with the CPU
  (`a_gradient_on_the_kernels_is_the_solvers_bit_for_bit` and
  `an_inversion_on_the_kernels_is_the_cpus_bit_for_bit` catch a miss without a GPU). There
  is no `cuMemFree`: memory goes with the context, so each run opens the card afresh (an
  inversion's `Compute::Device` is a function that opens it) and NVRTC's PTX is kept per
  process. On gauss (the log's "Inversions on a GPU", 2026-11-28) 30 iterations on
  Marmousi2's central part took 1 h 34 min on the card against 5 h 31 min on the CPU (an
  iteration 183 s against 642 s, 3.5 times; a shot's gradient 3.4 times, below the forward
  step's 4.4), and on Gullfaks's 3.8 M-node extrusion 3 h 52 min against 15 h 34 min (4.0
  times; 6.0 of the card's 8 GiB), with every iteration's model the CPU's bit for bit in
  both; fused multiply-adds were 1% slower and drifted to $3$–$7 \times 10^{-3}$ of a value
  by iteration 30. So inversions on gauss go to the card. Each iteration's line-search trial
  was then a forward run that the gradient at the accepted model repeated, 14% of an
  iteration on the card and 18% on the CPU; since 2026-12-22 that trial is the gradient run
  (the note "A search's first trial is the iteration's gradient run").
- **2D runs** (`points = [nx, 1, nz]`; `Grid::is_2d`, `Grid::spans`, `cpml::layer_widths`;
  the log's "A 2D solver", 2026-11-27). Plane strain on the 3D code, not a second solver: the
  kernels skip the $y$-derivatives, so a 2D step is bit for bit the 3D step of a field
  constant along $y$ (`a_2d_grid_steps_as_a_3d_slab_constant_along_y`, keep it), and the
  adjoint, gradient, Born, Hessian, inversion and memory plan are the 3D code, exact in 2D
  too (`just physics _in_2d`). No halo, layers or band across $y$; its spacing is 1 m, so
  sources are per metre of line; the time step is $\sqrt{3/2}$ times a cube's; blocks of 16
  rows (`ROWS_2D`). SH ($v_y$, $\sigma_{xy}$, $\sigma_{yz}$) is stored but stays zero unless
  a force along $y$ drives it. When the step gains a $y$-derivative, put it under
  `g.spans(1)` with the others, or the 2D grid reads past its rows. **In 2D the
  time-dispersion transform needs a record longer than the window used**: a 2D trace's tail
  never ends, the un-warp spreads its cut end across the trace, and a line force missed by
  0.014–0.072% cut at 0.4 s against 0.0002–0.0005% over the same 0.4 s of a 0.8 s run
  (`tests/common/line.rs` holds the closed forms). `gradient --surface` refuses 2D grids.
- **The Hessian** (`src/born.rs`, `src/hessian.rs`, `Inversion::gauss_newton_product`,
  `Inversion::hessian_product`, `[inversion] hessian_probes`; the log's "The Hessian",
  2026-11-27). The Born run is the solver's own step on $\delta v$, $\delta\sigma$ with the
  forward run's velocity change and strain rate as sources, through the material averaging
  differentiated forward (`MaterialChange`): the gradient's correlations untransposed, so its
  exact transpose ($\le 1.6 \times 10^{-7}$). Keep them in step: when `gradient::correlate` or
  `to_nodes` changes, `MaterialChange` and `hessian::add_factors_change` must follow (the
  Born and Hessian physics tests catch a miss). Full products add a second adjoint run, driven
  by the residuals' change and by the adjoint wavefield scattered as the Born run scatters
  the forward one, and the change of `to_nodes`'s factors (free surface, shear harmonic
  means) and of the conversion to vp, vs, ρ; they match differences of the gradient to
  $\le 6.3 \times 10^{-5}$, with Gauss–Newton 1.5–4.4% apart. Products replay checkpoints
  whatever `reconstruct` says: the rebuilt field's drift made Gauss–Newton products
  $1.4 \times 10^{-5}$ asymmetric ($2.3 \times 10^{-3}$ with the time error kept), against
  $1.5 \times 10^{-6}$ replayed. L2 only (`Misfit::gauss_newton_source`). The Gauss–Newton
  diagonal from random adjoint probes, as a preconditioner, was worse than the illumination
  in every sphere case with the top fixed: unbalanced it hands vp a large share (cross-talk),
  balanced its shape, falling hundreds of times faster with depth, still leaves vs
  unrecovered. Opt-in, not a default. Against analytic answers: in Stokes's full space the
  Gauss–Newton product is $J^T J$ from Stokes's solution to $3 \times 10^{-5}$; against
  Lamb's problem the second-order part, which correlates the residual, is 8–70% off when the
  data are Pekeris's, since the residual then holds the free surface's error, and 0.6–15%
  with the solver's own data, so trust it only where the forward error is small next to the
  residual. A uniform change fills the layers, where the Born and second adjoint runs' stress
  sources lack the CPML's memory terms ($10^{-3}$ there, against $10^{-5}$ outside).
- **Rebuilding inside a surface** (`src/surface.rs`, `Strategy::Surface`, `gradient
  --surface`; the log's "Rebuilding inside a surface", 2026-11-27). Aaker et al.'s method
  (GJI 2020, `aaker2020gji`, not the GPU paper `aaker2020`), kept for comparison with the
  band: six values per face node of a closed box one node wide, recorded forward and injected
  into the time-reversed run, which is the solver's ordinary forward step with $\tilde v = v$,
  $\tilde\sigma = -\sigma$, forces withdrawn and moments added, its layers absorbing what
  leaks out. Each value is read onto the face's node plane, and spread back, with the
  stencil's own interpolation along the normal; the product of the masks gives edges and
  corners their shares. Exact at order 2 (the gradient to $1.4 \times 10^{-7}$ of the
  replay's: the check on signs, timing and masks, so keep that test). At order 8 the field is
  off by up to $6 \times 10^{-3}$ a node inside the faces ($3 \times 10^{-4}$ nine in), more
  at higher orders and about the same at any sampling (the injection's shape, not
  dispersion), and the gradient by $10^{-5}$–$10^{-3}$ of its largest value against the
  band's $10^{-7}$–$10^{-6}$, for a fifth of the band's records (`examples/layered.toml`'s
  gradient in 1.00 against 1.70 GiB, but 24–28% slower than checkpoints: the rebuild runs the
  CPML, the band's step back doesn't). So `invert` doesn't offer it. What cost time: the
  gradient is valid only $L + 1$ nodes inside the faces (`Bounds::region`; one node closer
  and μ's read the faces' values, $10^{-2}$ off even at order 2); a source two nodes from a
  face put errors of 0.3 into the rebuild; rigid walls send the leakage back; a face in water
  multiplies the late error by thousands and one on the seabed gives the largest error
  measured (keep faces in rock, the water outside); and short segments hurt it, unlike the
  band, since each starts from its end truncated while the field may be loud at the faces.
  The Marmousi2 configurations, 9 nodes across inside their layers, can't hold a surface.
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

- **Sources and receivers sit where they are** (`Grid::coordinates`, `Solver::axis_weights`,
  `Solver::field_weights`, `Stencil::interpolation_at`; the log's "Sources and receivers
  between nodes"). Positions are grid coordinates, whole numbers on a node (within 1e-9, so
  configurations on nodes read exactly as before, bit for bit). Between nodes a component
  interpolates along every axis it lies off, from the 2L values of its lattice (nodes or
  half nodes) around the point: Lagrange's weights for Taylor coefficients, and for
  optimised ones a minimax over the stencil's band of the *complex* error, which must be
  minimised as a modulus (part by part the optimum isn't unique, and the design picked
  needless phase error). Along z, values above a free surface fold onto their mirror images
  with the field's parity (`Field::lattice`: σzz, σxz, σyz odd). Pressure's adjoint applies
  the node's stiffness to the three weights, not its row sums: near the surface σzz's weight
  differs, and row sums broke the dot-product test (3.8e-4). Snapped, receivers 0.4 of a node
  off cost 8–18% against Stokes; exact, 0.001–0.007%. The physics tests keep the positions
  they used to snap to, written out: with exact positions one trace of the misfits' check
  put its time shift's lag change at the start, which the shift's kink makes no gradient
  check can pass.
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

- **The gradient against the exact kernels** (`studies/gradient_accuracy.rs`,
  `tests/common/stokes.rs`; the log's 2026-11-21 entry). In a homogeneous full space the
  kernels of an L2 trace misfit are closed-form correlations of Stokes's solution. Compare the
  solver's gradient times the sample interval over the cell volume, not the bare gradient: the
  misfit sums samples, it doesn't integrate them. And compare it with the exact correlations
  taken where the solver takes them (`Problem::grid_kernels`: ρ at the six velocity
  positions, half each; λ and μ's normal part at the node; μ's shear parts at the twelve
  shear positions, a quarter each), or the grid's sampling of the model, $O(h^2)$ and 4% for
  vs at 3.5 points per wavelength (11% for ρ), swamps the wavefields' error (0.26%). Kernels
  are singular at the source and receiver: compare outside half a dominant wavelength. Error
  in the traces and in the gradient differ: the gradient's was a quarter of the trace's at
  the default's coarsest grid, but with order 4 or the time error kept about the recorded
  residual's, 1.3–1.7 times the trace's.
- **Mutes and windows** (`[[inversion.mute]]`, `[[inversion.stage.mute]]`,
  `misfit::mute_weight`, `misfit::offsets`). A mute is a fixed diagonal weight by time and
  horizontal offset, applied before the filter to observed and synthetic traces alike, so the
  misfit is $\chi(FMs, FMd)$ and the adjoint source $MF\,\partial\chi$ (a unit test checks the
  pair transposes to $10^{-12}$). Before, not after, as the codes a research agent read do it
  (DENISE, SeisFlows, LASIF filter first): filtering first smears a muted arrival back across
  the line by about a period of the corner, and in its prototype turned a kept arrival's
  +0.100 s shift into -0.095 s; muting first leaked nothing. Offsets are between where the source and receivers are,
  worked out from the configuration (`offsets`) only when a stage mutes, and a misfit keeps
  them and its muted copy of the observed traces (both in `Misfit::held_bytes`). Weights and
  quiet traces are judged on the muted traces, so a window that removes a trace's arrivals
  drops the trace. Two mutes make a window; the stage's add to the inversion's. The
  exponential shape is time damping from a line rather than from first-arrival picks, which
  would depend on picking. Times are
  $m\,\Delta$ from the run's start, not the recorded fields' half-step times: a taper hides
  the difference.

- **Interfaces** (`just interfaces`, `tests/common/plane.rs`; the log's "A planar
  interface"). Sampled at the nodes (`interfaces = "nodes"`), an interface acts midway
  between the last node above it and the first below, wherever it lies: a layer's top on a
  node (both of `examples/layered.toml`'s interfaces are) reflects $h/v$ early, a first-order error
  (reflection misfit 35% for P, 57% for S at 20 and 11.6 ppw at $f_0$; transmission 6–7%).
  Midway it is second order and the same at orders 4 to 16: at interfaces the model's
  sampling, not the stencil, sets the error. Band-limiting density and the compliances
  $1/\rho v_p^2$, $1/\rho v_s^2$ (a sinc tapered over ±4 nodes) makes the reflection
  independent of the interface's position (P 1.2%, S 12.6%, second order); band-limiting
  the moduli themselves, or their logarithms, leaves a position error, and clamping the
  step's 7.3% overshoot costs most of the gain. It is the default since 2026-11-22,
  `[model] interfaces = "band-limited"` (`model::layer_profile`): a node is fluid if the layer it lies in is; a
  solid node takes the solids' S compliance alone, capped at half its P modulus near a
  fluid (λ ≥ 0); and an interface whose contrast would let the overshoot stiffen a modulus
  by more than 1.25 (`MAX_STIFFENING`, a compliance ratio above 3.7, as for water on rock)
  is cell-averaged instead, which never overshoots and also keeps it in place: at a
  contrast of 48 cell averages beat a clamped sinc (S 2.4–9.1% against 6.1–11.9%), at 2.8
  the sinc beats them. The overshoot makes some interface nodes faster than any layer
  (3022 m/s next to a 3000 m/s layer; 2179 m/s in 2000 m/s rock under water), so
  $\Delta t$ shrinks and `pml_vp_max` grows with it. Making it the default (the log's
  "Band-limited layers by default") took gradient checks that hold $\Delta t$ and the layers'
  damping and perturb down the gradient (a 3000 m/s layer just below a 3022 m/s plane was
  perturbed past it, which changed $\Delta t$); it doubled the walls-and-water wavefield's
  drift rebuilt backwards ($1.8 \times 10^{-6}$ against $9.6 \times 10^{-7}$, not traced)
  and moved the misfits' finite-difference checks within their noise; the rest of `just
  physics` is unchanged. Spheres are still node-sampled. The test grid stays
  exactly 1D only because the values outside its sides copy the nearest node's every half
  step (`extend_sideways`): with ordinary edges, waves from the sides spoilt the
  transmitted P wave by 5% at 10 nodes from them, and by 1% at 30.

- **The misfits meet the web page** (merged 2026-11-21). `InversionConfig.iterations` is now
  an `Option` (stages give their own), so ask `InversionConfig::stages()` how many iterations
  run, never the field. `view::InversionView` runs the stages: a later stage's start
  (`Inversion::begin_stage`: its filtered misfits, L-BFGS afresh, the receivers' side
  re-estimated) is a unit of its own (`Stage::Staging`), `Stage::Iterating` counts iterations
  over every stage, and a stage that finds no step ends that stage, not the inversion. The
  page's Gradient asks for `iterations = 0`; with stages that would be refused, so
  `InversionConfig::gradient_only` turns it into the first stage with no iterations (the
  gradient as that stage measures the misfit), in the view and in
  `memory::estimate_synthetic_inversion` alike (the estimate, made first, refused it once). The FWI tab chooses the misfit; stages are written in the TOML, and the
  Iterations field steps aside when there are any.
- **The web page edits, inverts and explains** (2026-11-21). The TOML stays the source of
  truth: the Settings form reads it (`settings::settings`, defaults filled in from `Config`) and
  writes into it (`settings::edit`, `toml_edit`), so comments and layout survive; new keys are
  typed by name (`INTEGER_KEYS`, every whole number `Config` has: `mechanisms = 3.0` doesn't
  read) and new tables follow their siblings (a table without a position follows the one
  before it). A value is replaced where it stands, not inserted again: toml_edit keeps the
  comment lines above a key in the key's decor, and `insert` formats a key it replaces
  afresh, which dropped them (2026-12-17: the Duration field took `loh1.toml`'s two lines
  on the test's 9 s with it; `a_value_set_again_leaves_the_configuration_and_its_comments`
  sets every value of every example). The page loads the single-threaded `pkg/` on its own
  thread for this, whichever solver runs. The FWI tab inverts synthetic data: the
  configuration is the start, a `[model]` block the truth, and `settings::synthetic` writes both
  with one `dt`, `pml_vp_max` and `optimised_for` (`inversion::shared_operator`: the faster
  model's time step and layers, the slower one's band), so the two are sampled alike and the
  downloaded pair, run through `run --shots` and `invert`, gives the page's misfits (checked:
  51.4, 20.7, 14.4, 8.6, 5.5% for `examples/sphere-inversion.toml`, in the browser, on the
  server and on the command line, with its sources snapped from y = 155 m to 160 m, as
  positions were then). `view::InversionView` steps it a unit at a time (a shot of
  observed traces, the start, an iteration) for the worker and for `vibe-rations serve`, where
  an inversion is a run of `kind=inversion` in a thread of its own; its pictures
  (`view::Pictures`) are counted in `memory::estimate_synthetic_inversion`, exactly. Two things
  it turned up: `Simulation::run` read the clock on every step, which panics in WebAssembly, so
  it now does only when reporting; and designing optimised coefficients took about 0.7 s
  (order 12, a band the design must shrink), paid by every run an inversion sets up, so
  `Stencil::optimised` remembers its last eight designs (bit for bit the same; 125 ns). The
  built-in browser's previews come from the main checkout's `.claude/launch.json`, so a
  worktree's build needs an entry there pointing at it (and its `out/`, since a separate
  `CARGO_TARGET_DIR` isn't in the shared volume).
- **The receivers' side of the illumination** (`receiver_runs`, `Inversion::receiver_energy`).
  The runs inject through `Solver::adjoint_op`, exactly as the adjoint injects residuals, and
  each trace by `Misfit::receiver_weights`, so velocity and pressure receivers weigh as they
  do in the gradient: exactly for L2 without mutes (with them, by each trace's mean squared
  mute weight, so a trace muted entirely weighs nothing), by each observed (muted) trace's
  energy (or slope's) for the time shifts and phases, which scale every trace by its own
  amplitude. Weighing those by
  component, as at first, let pressure (10⁶ times velocity) take over the estimate. A run
  needs no sources in the configuration; it steps the solver itself. With a Hadamard matrix's signs
  the cross terms cancel exactly (a unit test); with random ones only on average, which is
  enough for a preconditioner. Off by default: with the top fixed it changed little; with
  nothing fixed it helped (the log). The estimate is made at each stage's start and held
  (8 bytes per node, in the memory plan); the source side is still recomputed every
  iteration.
- **Scaling the parameters** (`[inversion.scale]`). A factor $w$ per parameter on the
  preconditioner is exactly a change of variables ($x = Dz$, $D^2 = w$), so it leaves the
  L-BFGS pairs, the Armijo test and the bounds valid; 1 keeps every result bit for bit. Don't
  equalise the classes automatically: relative unknowns already balance $v_s$ and $\rho$, and
  in a research agent's trial equalising amplified $v_p$, which these data barely constrain,
  into cross-talk ($v_p$ error 109–115% after 5 iterations). A
  smaller $\rho$ factor trades density's recovery for less cross-talk.
- **Misfits and frequency continuation** (`src/misfit.rs`, `[inversion] misfit`,
  `[[inversion.stage]]`). Every misfit is a function of the samples with its *exact*
  derivative, so the inversion's finite-difference check covers it
  (`the_misfits_gradients_match_finite_differences`): don't swap in a textbook adjoint source
  that assumes something about the data. Tromp et al.'s time-shift source $\dot s / \int s
  \ddot s$ assumes the observed trace is a shifted copy, and was 45% off for traces of
  different shape. Weights and trace selections come from the observed traces only; one that
  depends on the synthetic makes the misfit jump between models. The time shift is a
  parabola through the correlation's peak: continuous, but its derivative jumps where the
  peak changes lag, so check it at small steps ($h = 10^{-3}$, where round-off in the
  shifts holds it near $10^{-4}$). The phase misfit is
  regularised ($z/\sqrt{|z|^2 + \epsilon^2}$): taken literally, $\Delta\varphi^2$ has a branch
  cut and blows up where the synthetic lacks an arrival. The forward–backward Butterworth
  filter, started at rest, is symmetric, so it is its own adjoint; zeros appended to the end
  keep it so and stop the forward pass's ringing from being cut off (it distorted the last
  ~3/f_c of every trace), but steady-state starts or mirrored padding would not. A stage rebuilds the misfits (balancing weights from the filtered data)
  and clears L-BFGS, whose pairs describe the previous misfit.
- **Rebuilding the forward wavefield backwards** (`gradient_with`, `Strategy::Reconstruct`,
  `gradient --reconstruct`; the log's 2026-11-20 entry). `Solver::step_back_with` undoes a
  step with the same arithmetic, the kernels taking a sign of ±1 (which keeps the forward step
  bit for bit) and skipping the CPML; `Band` supplies what its stencils read from outside the
  nodes outside the layers: velocities on the whole shell L deep, edges included (the
  gradient's strain rates just outside the region read them), stresses on the faces they are
  differentiated across. Records are of the state *before* each step. The band is saved for
  segments, each replayed from a checkpoint at its start, which resets the drift; the whole
  run as one segment needs no replay but more memory than checkpoints except on large grids.
  The drift is single-precision round-off, $10^{-7}$–$10^{-6}$ of the gradient, set by the
  loudest stretch of the field in a segment; the layers and the free surface add nothing
  (rigid walls drift the same), water five times more (not traced). Inside the layers the
  rebuilt field and gradient mean nothing. **An inversion alone on the CPU rebuilds by
  default** since 2026-11-24 (`[inversion] reconstruct`, `false` to replay checkpoints, bit for
  bit; on a card or spread over workers it replays unless `true` is written; its plan
  exact, 2.44 against 4.41 GiB on `examples/marmousi2/central.toml`): five iterations there
  rebuilt and checkpointed reach the same model to about $10^{-5}$ of the update and the same
  misfits to every printed digit, about 16% slower (the log's 2026-11-24 entries).
  `gradient` still replays checkpoints unless given `--reconstruct`, so it stays exact. When `gradient` gains an array, add it to
  `Plan::gradient_memory`, `Plan::reconstruction_memory` and `Plan::surface_memory`; when the step gains an
  operation, `step_back_with` must undo it in reverse order (`steps_back_inside_the_band`
  and `the_rebuilt_wavefield_follows_the_run` catch a miss).
- **Marmousi2** (`just marmousi2`, `examples/marmousi2*`, `vibe-rations extrude`; the log's
  "Marmousi2" entries). The model isn't in the repository: `examples/marmousi2/fetch.sh`
  fetches 467 MB of SEG-Y from the Madagascar project's mirror (SEG's own link answers 403)
  into git-ignored `data/` and checks SHA-256 sums; `convert.sh` writes sections, (nz, nx),
  into git-ignored directories beside the configurations, so their paths have no `..` (the run
  server refuses those). `extrude` averages a 2D section onto the nodes (Backus's harmonic
  moduli, a node fluid by majority, so the seafloor stays within half a node). The soft
  sediments under the seafloor ($v_s$ from 303 m/s at 25 m) set the grid and hold most of the
  late energy and the gradient. The whole section's gradient needs 15 GiB, so gradients use
  the central 6 km (4.3 GiB). **Inverting it** (`studies/marmousi2_study.rs`, `just
  marmousi2-study <name>`; the log's Marmousi2 entries of 2026-11-21 and 23). From the start
  smoothed over 250 m, the slow seafloor waves carry most of the central 6 km's misfit and
  turn $v_s$'s gradient the wrong way below 750 m. Muting them (`[[inversion.mute]]`, keeping
  what arrives before a 600 m/s line) stops that there.
  **On the held-out western 6 km the ranking reverses** (`Case::part("west", …)`). There the
  start's $v_s$ under the seafloor is within 4% of the truth's, against 18% fast in the centre
  (`seafloor_speeds`), so the slow waves stay within half a cycle. L2 alone recovers $v_s$
  best, and the mute makes $v_p$ worse near the seafloor. The slow waves help where they
  aren't cycle-skipped and hurt where they are. So a mute is a per-dataset decision: don't make one a default.
  **The slow-wave phase check** (`phase_check`, `phase_mutes`; the log's 2026-11-25 entry)
  tests it from the data: the phase of the observed against the start's traces after the
  slow waves' line, unwrapped along offset per shot and side, summed over components with the
  balancing weights ($v_x$ alone is meaningless near the source). It tells the parts apart,
  and its mutes (`[[inversion.mute]]` `shot`, `spare`, `spare_taper`: a fixed weight, so the
  adjoint stays exact) keep the west's L2 result; in the centre they recover only a third to
  a half of the plain mute's gain for $v_s$ below 750 m, at 1.2 or 2.4 Hz alike, so half a
  cycle is necessary, not sufficient. Split by its mutes (the log's 2026-11-26 entry), what
  still turns $v_s$ away is the slow waves beyond 300 m on the sides it passes whole. A start
  smoothed through its slownesses (`extrude --slowness`) is less fast under the central
  seafloor (+11.4% against +18.2%) but only moves the wrong-way update up; with Poisson's
  ratio capped at 0.25 (`extrude --max-poisson 0.25`, the model the published elastic
  inversions use) $v_s$ moves the right way at every depth, so the soft seabed is the
  difference. `[inversion] fixed_below` holds the model at and below a depth, for layer
  stripping; the top 250 m inverted first, alone, barely moves in the centre, and the
  inversion after it ends where L2 alone does (the log's "layer stripping by depth"). With
  the truth put back under the seafloor in the start (475–700 m; `true_top_l2`, an oracle
  control after Aaker et al. 2020, the log's 2026-11-28 entry) two thirds of the start's
  misfit goes, and the centre's $v_s$ update below 750 m stops pointing away (cosines +0.10
  and −0.03 against −0.15 and −0.17) but still adds error (1.056 and 1.076); left free, the
  true top is spoilt; and a top right only down to 575 m is worse at 750–1000 m than the
  smooth start (1.228 against 1.095). So the start's error under the seafloor isn't what
  limits the centre, and a shallow start from the data can't be the remedy by itself. Held
  fixed instead (`fixed_true_top_l2`, the log's 2026-12-20 entry), the true top stays true,
  but the update below it still doesn't turn towards the truth: the centre's $v_s$ drifts
  away less far, and the west's $v_p$ takes up what the free top took. Past the offset where the line meets the 3.5 s record's
  end (about 1.6–1.8 km) the window is empty and the check judges nothing.
  Judge a variant by the error ratio and the cosine with the true update by depth band, not by
  the misfit, and on both parts, within four nodes of the receivers' plane (`ACROSS`: over the
  whole section's 5 km across, which one line of shots barely sees, every number is within 1%
  of 1). The whole section (`whole.toml`, 25 hours and 48 GiB on gauss with checkpoints, 22 GiB rebuilt; `whole_by_region`)
  shows both parts' behaviour in one survey: with one mute, $v_s$ improves where the start
  is within half a cycle and drifts away at 10.5–14.5 km, where it isn't. **Beware of tuning to one dataset:** the line, the stage
  corners and the central ranking were chosen on the central 6 km against its own truth, and
  the held-out part overturned them. Work settings out from the observed data, the start and
  the source (`slow_waves_mute` derives the line from the start's slowest seafloor $v_s$:
  616 m/s there, 690 in the west). Picking the slow
  waves' speed from the gathers failed (stacks and f-k within 1 km: the direct wave holds the
  energy, the slow waves the misfit). Each variant is 45–65 minutes and 2.4 GiB rebuilt (4.4 with checkpoints), so run
  them one at a time. Without the files, `tests/examples.rs` only parses the
  configurations and `web/build.sh` leaves them out; both images' `marmousi2` stages (the
  same) fetch and convert them themselves, so the hosted page and the solver image's have
  them.
- **Model files in the browser** (`model::Files`). A browser has no files: the worker asks
  `Simulator.modelFiles` what a configuration names, gets those from `web/www/files.js` (the
  visitor's own, kept with the configuration they were opened for, or fetched relative to
  `examples/`, once each; the page's thread has its own for the plan), and hands them over as `ModelFiles`; `Model`, `memory` and `Simulation` read them from
  `Files::Memory` as they would from `Files::Dir` (a plan's extremes a piece at a time,
  `npy::stream_in`, decoding no copy of them: a 32-bit WebAssembly holds the files once; the
  page keeps its plan's `ModelFiles` while the same files are planned, and a bundle is pieces
  it joins with its own arrays, `settings::bundle_pieces`). Sections, (nz, nx), keep the downloads
  small: Marmousi2 at 25 m is 1.2 MB as sections against 47 MB as a 41-node-wide grid.
  Inversions in the browser (`Inverter`, `InversionView`) still take layers and spheres only:
  they read models from a directory, which the page hasn't got.
- **The inversion meets this branch's defaults** (merged 2026-11-20). (1) `Inversion::new`
  pins `optimised_for` at the starting model's points per wavelength (the coefficients
  would otherwise change with every model it tries) as well as $\Delta t$ and
  `pml_vp_max`, and takes the vp bound from the stability limit of the stencil it runs,
  not Taylor's. (2) The inversion's finite-difference check failed at
  $3.1 \times 10^{-5}$: its surface line's end receivers, fine with the cubic, read the side
  layers with eight-point interpolation. Clear of them, the check scatters between
  $10^{-7}$ and $5 \times 10^{-5}$ for $h$ from $2 \times 10^{-3}$ to $1.6 \times 10^{-2}$:
  round-off in single-precision traces below $h \approx 10^{-2}$, the extrapolation's $h^4$
  above. It now runs at $h = 10^{-2}$ ($4.0 \times 10^{-6}$) and refuses receivers next to
  the layers. A check that looks off by a few $10^{-5}$ at one $h$ may be noise: try
  several before blaming the gradient. (3) The gradient's illumination array and the
  inversion's own arrays are in the memory plan, exactly (`memory --invert`).
- **Inversion** (`Inversion`, `invert`): L-BFGS on relative changes $m/m_0 - 1$, each source
  a shot, with $\Delta t$, the layers' damping (`pml_vp_max`) and the optimised
  coefficients' band (`optimised_for`) fixed at the starting model's so the misfit is smooth
  and the gradient exact. Unpreconditioned, the updates pile
  up around the sources and the surface receivers, and a sphere below hardly moves (55% of
  the misfit left after 4 iterations, the sphere's $v_s$ error 99%). Dividing by the
  illumination (source side) and holding the top fixed around the sources and receivers
  (`fixed_above`) gave 6.6% and 78% after 6. The line search almost always takes the full
  step at the first try. Forces recorded at the surface barely see $v_p$ in a sphere half
  a P wavelength across. The bounds keep $\lambda \ge 0$ whichever parameters are inverted
  ($v_p$ projected first; $v_p \ge \sqrt2\, v_s$ where $v_s$ is fixed): without that, an
  inversion of $v_p$ alone reached an unphysical model and aborted. A trial the solver can't
  run shortens the step; unknowns pinned at a bound drop out of the direction. Check an
  inversion's gradient *down the gradient*: along a random direction the predicted change
  cancels and round-off swamps it. Details: the log.
- **The adjoint and gradients meet this branch's defaults** (merged 2026-11-20). (1) The
  time-dispersion transform: `gradient` un-warps the traces after the forward run, as `run`
  does, so the misfit is of the same traces as observed data from `run`, and
  `Simulation::recorded_residuals` takes its derivative back through the transform's
  transpose to the samples the solver recorded, which `Adjoint` injects. (2) Optimised
  coefficients follow the model's slowest wave, so a finite-difference check or an inversion
  must pin `[scheme] optimised_for`, or each model gets its own operator (`with_model`
  warns). (3) Receivers interpolate from as many values as the stencil spans, four nodes at
  order 8, so "next to a layer" now means within four nodes: two test receivers that sat
  two nodes in (fine for the cubic) read damped values and made the dot-product test
  2.4e-7 and the gradient check worse, looking like a layer leak until
  `receivers_next_to_layers` named them. The dot-product and gradient checks now assert none.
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
- **Stencil coefficients are optimised by default** (`[scheme] coefficients`, opt out with
  `"taylor"`; `Stencil::optimised`). With the time error removed, the phase error per node,
  $\lvert \mathbf K \rvert - \lvert \mathbf k \rvert h$, is the whole error, so the
  coefficients minimise its largest value over all 3D directions and all wavenumbers up to the
  run's shortest wavelength (Lawson's algorithm; Holberg 1987 did the same for group
  velocity), weighted by $(k/k_{\text{band}})^{-2}$ and capped at $10^{-4}$ per node
  (`PHASE_TOLERANCE`), shrinking the band if need be. Both choices were measured: an
  unweighted minimax, or a cap of $10^{-3}$, spread the error onto long waves, and P waves
  and the explosion test came out 2–4× worse than with Taylor; with them nothing measured
  got worse beyond noise. Gains: S at 3.0 ppw, 19% → 7.3% (order 8), 6.5% → 0.89% (12),
  2.9% → 0.42% (16); order 8 at 4.6 ppw, 1.2% → 0.19%. The band follows the model's slowest
  wave, so an inversion must pin it (`optimised_for`) or the operator changes between
  iterations. The interpolation weights are optimised over the same band.
- **Leapfrog's time error is removed from the traces by default** (`[scheme]
  remove_time_dispersion`, opt out with `false`; `src/tdt.rs`; Wang & Xu 2015, Koene et al.
  2018). It is a warp of the frequency axis, the same for every medium and stencil, so
  pre-warping the sources and un-warping the traces leaves only the spatial error, and
  $C = 0.85$ (the default with it) costs no accuracy. Order 8 then matches $C = 0.3$ in 2.8
  times fewer steps; orders 12 and 16, time-limited at 0.3, become 8–12 times more accurate.
  Our pair is Koene et al.'s eqs. 13–17 (checked against the article: no amplitude factors,
  zero-padding to twice the length); they don't discuss the time origin. Timing matters here:
  forces enter at $n\Delta t$, moments at $(n + \frac12)\Delta t$, velocities are read at
  $(n + \frac12)\Delta t$ and stresses at $(n + 1)\Delta t$; the warp is about $t = 0$.
  Traces are final only after the last step (`Simulation::finish`, which `run` calls);
  snapshots stay warped; the layers are only approximately transformed. **For the adjoint:**
  residuals of finished traces must go through the transposed transform
  (`Simulation::trace_warp(c)` → `Warp::apply_transpose`) before they are injected. Koene et
  al. criticise Wang & Xu for using that adjoint as the forward transform; here it is used
  only for adjoint sources, where it is the exact transpose of the data operator.
- **The free surface is the largest error for surface waves** (`tests/common/lamb.rs`,
  `a_force_on_the_free_surface_matches_lambs_problem`, `lambs_problem_on_finer_grids`; the
  log's "The free surface against Lamb's problem"). Against Pekeris's closed form for a
  vertical force on a Poisson solid, the surface's $v_z$ misfits by 15–28% at the default's
  4.6 points per shortest S wavelength (10.6 per Rayleigh wavelength at $f_0$), and 3.3–3.8%
  only at 42: the Rayleigh wave runs about 1% fast (second order) and its swing is 3–6% too
  large. The order and the time error change nothing. **The excess is the evenly mirrored
  $v_z$'s kink** (`the_free_surface_excess_by_frequency_and_depth`; the log's 2026-11-23
  entry): interpolating $v_z$ onto the surface reads it as if from $0.34\,h$ below, and a
  surface force acts from there, so each end on the surface over-reads the Rayleigh wave by
  about 11% per unit $kh_R$, in proportion to frequency at a fixed $h$, source and receiver
  alike; with both at $h/2$, on $v_z$'s own points, there is none. Check such a hypothesis
  with pairs of runs that differ in one end alone: the free surface's other errors cancel in
  the difference. What is left with no kink is a negative error growing about as $f^2$
  ($-1.2$% at 15 Hz and 5 m) and the speed error, which sets the misfit from 15 Hz up.
  **`[boundary] surface_slope`** (opt-in, `Solver::continue_with_slope`; the log's
  "Continuing the mirrored fields with their slope") folds evenly mirrored fields onto their
  images as $v(-\zeta) = v(\zeta) - 2\zeta\,\partial_z v(0)$, the slope from six values below:
  linear in the fields and independent of the model, so sources stay the receivers' transpose
  and the gradient stays exact, with no change to the gradient code. Each end's excess falls
  from about 11% to 2.5% per unit $kh_R$, Lamb's misfit at 2.5 m from 3.3–3.8% to 1.3–2.3%.
  Not the default: per travelling component it beats the mirror up to a vertical wavenumber of
  about 1.1 per node and loses above it; it reaches six nodes down; and switching would move
  baselines (P doubling 2.52 → 2.85% at 10 m against its plane-wave reference, the same 2.2%
  limit on finer grids; reciprocity to about 1.1e-6; the walls-and-water gradient check needs
  $h = 8 \times 10^{-3}$ for its $h^4$, and the time-shift check $5 \times 10^{-4}$ to miss a
  lag change). The boundary condition's slope, $-\frac{\lambda}{\lambda + 2\mu}(\partial_x v_x +
  \partial_y v_y)$, would have none of those faults but depends on the model, so the gradient
  would need the point operators' derivative (or the ratio pinned, as $\Delta t$ is). The P-doubling test's 2.5% is mostly its own reference
  (doubling is exact only for a plane wave; on finer grids it tends to about 2.2%), so it
  can't show this. Pekeris's formulas came from the article's scanned pages (PMC528118); his
  eq. 66 gives the horizontal component, not implemented.
- **A research brief** (another agent's literature review and von Neumann analysis,
  2026-11-20) was checked: its numbers reproduce (`docs/analysis/time_dispersion.py`), the
  transform and the stencil-matched interpolation came from it, and the log's entry lists
  what remains, in its open questions. Its references came from memory: check any on
  Crossref before citing it.
- **Gradients are those of the discrete run** (`gradient::gradient`): the multipliers of the
  forward equations are $W B^{-1} \tilde v$ and $-W \tilde\varepsilon$, with the adjoint
  strain $\tilde\varepsilon$ *summed* from the adjoint strain rates (not $M^{-1}\tilde\sigma$:
  singular in fluids, cancels digits where $\mu \ll \lambda$), then the chain rule through
  the material averaging (once per slot a node fills: the grid's last planes clamp) and the
  free surface's plane-stress moduli. Finite differences agree to $\le 7.4 \times 10^{-5}$
  (CPML at orders 4 and 8; rigid walls with water and uneven spacing) only after
  Richardson's extrapolation: plain central differences in single precision have an $h^2$
  error of percents down to $h \approx 2 \times 10^{-3}$, below which round-off takes over.
  In a finite-difference check, hold $\Delta t$ and `pml_vp_max` at the model's, as
  `gradient_check` and an inversion do: with $\Delta t$ from a Courant fraction both follow
  the fastest node, which a perturbation may move. And perturb down the gradient (random
  amounts, the gradient's signs): along random signs $v_p$'s change cancelled tenfold and
  the check sat on round-off, $2.5 \times 10^{-5}$ to $5 \times 10^{-4}$ by step. The forward field is replayed from
  checkpoints (`Solver::state`, `restore`), bit for bit; a unit test checks every interval
  gives the same gradient. Receiver components may not repeat: a second `p` once went into
  the adjoint run but not the adjoint strain and flipped the gradient's sign.
- **The adjoint is the forward solver run backwards** (`Adjoint`), not separate kernels.
  Transposing the discrete step gives the same step in reversed order with $\tilde v =
  \lambda_v$, $\tilde\sigma = -\lambda_\sigma$. Adjoint step $m$ pairs with forward step
  $n = N - 1 - m$: a velocity residual from forward step $n$ enters during adjoint step $m$
  as a unit force (`Solver::adjoint_op`); a pressure residual, read from $\sigma^{n+1}$, one
  adjoint step earlier as an isotropic stress source $\Delta t\,K/V$, and the last one is the
  initial state, mirrored above a free surface (a receiver a node below the surface is what
  tests that). The dot-product test holds to $8.3 \times 10^{-8}$ (single precision) with
  rigid walls or CPML, orders 4 and 8. Receivers *inside* a layer break it by up to
  $1.4 \times 10^{-3}$, and a velocity receiver whose interpolation reaches into one (the
  first node outside at order 4, the first four at order 8) by up to $2.8 \times 10^{-5}$,
  since it reads damped values (`Simulation::receivers_next_to_layers`; `gradient` warns). For a dot-product test, give
  the residuals the data's signs and weight the components equally: random signs cancelled
  50-fold and made round-off look like $10^{-4}$, and pressure outweighs velocity by $10^6$.
- **Error propagation into adjoint fields** is a main research interest for what comes next:
  forward-field error (dispersion, interfaces, free surface, layers), reconstruction error,
  and their effect on gradients. Design the adjoint so each can be measured separately (see
  the log's open questions).
- **Physics test baselines at the default, order 8 with optimised coefficients at
  $C = 0.85$, the time error removed** (fail if they get worse; update this list if they get
  better): explosion vs analytic 0.005–0.007%; point force vs Stokes 0.001–0.005%;
  free-surface P doubling 2.52% (mostly the reference, above); Lamb's problem at 10 m,
  15.5%, 21.4%, 28.2% at 150, 240, 330 m and 22.5% on the diagonal (at 5 m with
  `surface_slope` 4.3, 6.2, 8.2 and 6.5%, the swing within +0.43%; reciprocity with it
  $\le 1.1 \times 10^{-6}$, the dot-product test $\le 9.6 \times 10^{-8}$); a planar interface midway
  between nodes, plane P and S waves, direct 0.010% and 0.026%, reflected 0.72% and 7.5%,
  transmitted 0.078% and 0.44%; band-limited, on a node and a quarter of one off, reflected
  1.19% and 12.8% at worst, transmitted 0.125% and 0.76%; CPML reflection
  $1.7 \times 10^{-4}$ of the peak without a free surface, $1.9 \times 10^{-3}$ along one;
  reciprocity $\le 8 \times 10^{-7}$ (orders 4 and 8; between nodes too); the adjoint
  dot-product test $\le 8.3 \times 10^{-8}$ (between nodes $5.9 \times 10^{-8}$); a point
  force between nodes 0.001–0.007%; the gradient between nodes $v_p$ $2.4 \times 10^{-7}$,
  $v_s$ $7.3 \times 10^{-5}$, $\rho$ $1.1 \times 10^{-5}$; gradients against extrapolated finite differences down the
  gradient $\le 7.4 \times 10^{-5}$ ($v_s$, the extrapolation's $h^4$ error; $v_p$ and
  $\rho$ $\le 1.2 \times 10^{-5}$); the sphere inversion leaves 17.9% of its misfit and 91.9% of the $v_s$
  anomaly after 3 iterations, and its gradient matches finite differences to
  $4.9 \times 10^{-6}$ (at $h = 10^{-2}$; $4.0 \times 10^{-6}$ node-sampled, both within
  the check's round-off); the rebuilt wavefield retraces the run to
  $\le 1.8 \times 10^{-6}$ of each array's peak (walls and water; $\le 1.2 \times 10^{-6}$
  node-sampled) and its gradient the replay's to
  $\le 6.2 \times 10^{-7}$, and on the reconstruction path the finite-difference checks give
  the replay's numbers; the Born run against extrapolated differences of the traces
  $\le 1.6 \times 10^{-4}$ (walls and water's ρ; $\le 8.6 \times 10^{-5}$ at orders 4 and
  8) and the gradient its transpose to $\le 1.6 \times 10^{-7}$; the Hessian's product
  against differences of the gradient $\le 6.3 \times 10^{-5}$, and the Hessian between nodes
  (`hessian_block`) against the products $\le 2.1 \times 10^{-7}$ (order 8
  $6.8 \times 10^{-8}$; in 2D $\le 1.2 \times 10^{-7}$); the gradient against the exact
  kernels at 3.5 points per S wavelength (`studies/gradient_accuracy.rs`), the wavefields' part
  0.26% (S) and 0.12% (P) in the Fresnel zone, +0.19% and −0.10% along a smooth change; the 9 s soft-sediment run drains to
  $\le 3 \times 10^{-6}$ of its peak. With attenuation ($Q_p = 50$, $Q_s = 25$): the
  explosion 0.004–0.007% and the point force 0.002–0.008% against their closed forms with
  the stepped mechanisms' speeds (0.016–0.032% for the explosion if the moduli are taken at
  the traces' own frequencies); plane waves' $Q$ within 0.1% of the mechanisms' and their
  phase speeds within $4 \times 10^{-5}$ at 5, 10 and 20 Hz, their records within 0.08% (P)
  and 0.03% (S), which is the reflection off the layer above the plane of sources (0.09% and
  0.04% without $Q$); a model that
  loses nothing, sent through the relaxation, within $4.9 \times 10^{-7}$ of the elastic
  run; the 9 s run with $Q$ drains to $3.2 \times 10^{-7}$; and with a $Q_p$ and a $Q_s$ of
  their own in every layer and the sphere (`_attenuate`), the dot-product test
  $\le 7.7 \times 10^{-8}$, gradients against finite differences $\le 1.6 \times 10^{-5}$
  ($v_p$), $6.9 \times 10^{-5}$ ($v_s$) and $9.5 \times 10^{-6}$ ($\rho$), the inversion's
  gradient $1.1 \times 10^{-5}$, the Born run $\le 1.1 \times 10^{-4}$ and the gradient its
  transpose to $\le 2.7 \times 10^{-8}$, the Hessian's product $\le 3.1 \times 10^{-5}$
  (bounded at $8 \times 10^{-5}$) and the Hessian between nodes within
  $1.0 \times 10^{-7}$ of the products; for a change of $1/Q_p$ or $1/Q_s$ the Born run
  $\le 2.4 \times 10^{-4}$ (the better of plain and extrapolated differences, bounded at
  $5 \times 10^{-4}$) and the gradient its transpose to $\le 1.8 \times 10^{-7}$, and the
  Hessian's product wherever $Q$ takes part $\le 9.0 \times 10^{-5}$ (bounded at
  $2 \times 10^{-4}$; twelve deliberate faults gave $9.4 \times 10^{-4}$ and more). In 2D (`_in_2d`, `line_`): the line explosion
  0.003–0.006% (velocity) and 0.002–0.005% (pressure), the line force 0.0002–0.0005%, both
  over the first half of their runs; reciprocity $\le 5.3 \times 10^{-7}$; the dot-product
  test $\le 6.6 \times 10^{-8}$; gradients against finite differences $\le 3.5 \times 10^{-5}$
  ($v_s$; rebuilt the same); the rebuilt wavefield $\le 1.0 \times 10^{-6}$; Born
  $\le 9.8 \times 10^{-5}$ and its transpose $\le 1.7 \times 10^{-7}$; the Hessian's product
  $\le 3.8 \times 10^{-5}$ (the three were $8.1 \times 10^{-5}$, $9.9 \times 10^{-8}$ and
  $3.5 \times 10^{-5}$ before set-up took its maths from `libm`, which moved the
  walls-and-water case's last bits: round-off and the extrapolation's error, not the scheme);
  the inversion's gradient $1.7 \times 10^{-6}$ and its products' asymmetry
  $\le 3.0 \times 10^{-8}$. With Taylor coefficients: 0.002–0.006% (near exact
  for these long waves), 0.001–0.008%, 2.53%, the same layers, $\le 7 \times 10^{-7}$. With
  the time error kept at $C = 0.3$ (the default before): 0.07–0.19%, 0.03–0.09%, 2.40%,
  $3.9 \times 10^{-4}$, $2.1 \times 10^{-3}$ and $1.9 \times 10^{-6}$; with cubic receivers
  before that, the first two were 0.11–0.26% and 0.07–0.18%. At order 4 with $C = 0.85$
  and the time error kept: 0.7–1.6%, 0.3–0.8%, 1.9%, $1.5 \times 10^{-4}$ and
  $1.8 \times 10^{-3}$.
- **Order 8 is the default** (`config::default_courant`). With the time error kept,
  order 4 at $C = 0.85$ benefits from cancelling time and space errors; orders $\ge 8$ at
  0.85 are *worse* than order 4, and only beat it at $C \approx 0.3$–$0.5$, so 0.3 was the
  default until the time error was removed. Order 8 needs about 4.5 points per S wavelength
  for about 1% after ten wavelengths, where order 4 needs 8–9: about 3.4× less compute and
  5.5× less memory. Time–space-optimised coefficients looked good for one speed in a von
  Neumann analysis and failed for other speeds, so they were not adopted. Details: the log.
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
- **Compute:** compile in the dev container; running what it builds on the host is fine (the
  maintainer wants the extra cores), e.g. the web app in a browser on the host.
- **Snapshots:** colour $\propto \sqrt{|u|}$, scaled by the 99.5th percentile of $|u|$. A
  Gaussian moment rate leaves a static stress at the source that swamps pressure (`p`)
  sections; velocity has no static part, so the examples snapshot velocity. In a soft
  near-surface layer the surface amplitudes dominate a vertical section; that is physics.
- **The CPML instability along a free surface.** With a free surface, a soft layer
  ($v_p/v_s \approx 3.3$) and CPML side layers, the field grew exponentially from about 2 s,
  starting in the layer corners at the surface (Festa et al. 2005). The free surface alone
  (no PML) was stable; larger $\alpha$, $\kappa_{\max} = 4$ and a smaller $\Delta t$ didn't
  help. The fix is a plain damping $\exp(-p\, d\, \xi^3 \Delta t)$ in the $x$ and $y$ layers,
  only when there is a free surface: `pml_sponge`, default $p = 0.2$. The measured trade-off
  is in the log.
- **Sources on the free surface act on half a cell.** $v_x$, $v_y$, $\sigma_{xx}$,
  $\sigma_{yy}$, $\sigma_{zz}$ and $\sigma_{xy}$ on the surface plane stand for half a cell
  (their other half is the mirror image), so their source weights are doubled
  (`Solver::cell_share`). Without it, reciprocity with one end on the surface was off by
  exactly 2.
- **The free surface mirrors velocities evenly.** First version: second-order derivatives
  next to the surface. They were not the adjoint of the stress-imaging operators, energy
  wasn't conserved, and the free-surface misfit was 7.6%. Mirroring $v_x$, $v_y$ and $v_z$
  evenly ($\sigma$ oddly) makes the pair adjoint for any stencil length and brought it to
  1.9%. The textbook image method (Fichtner 2011 §3.2.3; Graves 1996) instead derives the
  velocities above the surface from the boundary conditions. It hasn't been tried here; any
  alternative must pass the reciprocity and long-run tests.
- **Receiver and source interpolation is as long as the stencil** (`Solver::stagger_weights`
  onto a node, `Solver::axis_weights` anywhere): $2L$-point Lagrange from the staggered
  values onto the node. Averaging two values costs
  about $\cos(kh/2)$, roughly 2% at 8 points per wavelength; the cubic
  $(-1, 9, 9, -1)/16$ cut the misfits roughly threefold, and at order 8 the eight-point
  weights halved them again (at 4.5 ppw and $2.5 f_0$ the cubic loses 7.6% per receiver,
  eight points 1.0%). Reciprocity rose from $1.5$ to $1.9 \times 10^{-6}$: more terms of
  single-precision round-off, not a loss of the transpose.
- **Performance** on the container's 4 cores (Apple Silicon, Colima VM with 8 GiB): order 4
  about 220 Mcell/s, 8 about 160, 12 about 130, 16 about 105. With 8 CPUs and 24 GiB
  (2026-11-23) order 8 runs `examples/layered.toml` at 176 against 156: memory bandwidth,
  not cores, limits it. (Both before the bands below; not measured on the Mac since.) Memory
  is 17 padded f32 arrays plus CPML memory: the examples need 0.1–0.2 GiB. **Since
  2026-11-25** (`solver::sweep`, `src/simd.rs`; the log's "Faster updates") the work splits
  into bands of four whole rows (`BAND_ROWS`), each task marching up its column of planes a
  row at a time through nine scratch rows, so the $2L$ planes the $z$-derivatives read come
  from the cache; and on x86-64 the loops are compiled twice, plain and with AVX2 without
  FMA, picked at run time (`VIBE_RATIONS_SIMD=off`: the plain ones; `kernels` in `run.json`).
  Results are bit for bit the same either way and however the work is split, and must stay
  so: everything called in the loops is `#[inline(always)]` (a call left out of line runs
  plain code inside the AVX2 copy), and no `mul_add` or FMA in those two copies (it rounds
  differently; the fused copy above is a third, by request).
  On gauss the default build went from 91 to 111 Mcell/s on `layered.toml` and 85 to 114 on
  the whole Marmousi2 section's grid, a central gradient from 119 to 102 s, and a native
  build no longer pays (1–3%). AVX2 alone gave 11–27%, so the default build was limited by
  its arithmetic as much as by memory. Parts of rows were slower (prefetchers), and so were
  wider bands in whole columns (too few tasks for 12 threads). **On the Mac** (natively,
  2026-11-26; the log's "The faster updates on the Mac"), with the plain loops and the bands,
  the whole section's grid went from 282 to 318 Mcell/s and `layered.toml` from 211 to 229,
  but Marmousi2's central part lost 16% forward (237 to 198) and its gradient 20% (51 to
  62 s): 8% on one thread, where its planes already stay in cache, and the rest from its 41
  rows making 11 tasks for 10 unequal cores. So the Marmousi2 studies run slower on the Mac
  than before (`l2` 2,586 against 2,032 s, the same model byte for byte); don't compare
  their wall times across the merge (`cf68d48`).
- **Next:** elastic FWI; the README's roadmap lists the steps.
