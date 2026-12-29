# Notes on inversion: L-BFGS, misfits, mutes, preconditioning, shots over workers, Marmousi2, ocean-bottom gathers

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **Damping from each trace's onset** (`[[inversion.mute]] onsets`, `onset.npy`; the log's
  2026-12-29 entry). Brossier, Operto & Virieux (2009) damp each trace from its own
  first-arrival time. One straight line on the Overthrust's offsets to 20 km lay 0.12–0.22 s
  before the first breaks at the median from 6 to 12 km and 1.37 s at worst, so the
  strongest damping ($\tau$ 0.67 s) took 16–28% of the diving waves there, and 87% at worst:
  the very arrivals it is meant to keep. The onsets are picked once, outside the solver (`first_breaks.py --onsets`), and
  travel with the observed traces, one file a shot like `time.npy`, rather than through the
  configuration: the picks belong to the data. Only an inversion with such a mute keeps them,
  shared by every stage's misfit and counted once in its plan (4 bytes a receiver).

- **A step smoothed inside L-BFGS** (`update_smoothing`, `inversion::Smoothing`; the log's
  2026-12-29 entry). Brossier, Operto & Virieux (2009) smooth their updates. In L-BFGS's
  two-loop recursion the preconditioner is the initial inverse Hessian, applied between the
  two loops (Nocedal & Wright 2006), so the smoothing is made part of it, not a filter on
  the gradient. Smoothing the preconditioned gradient, $S P g$, is not symmetric,
  and L-BFGS's pairs would then not describe one matrix. The first symmetric form tried,
  $\sqrt P\, G G \sqrt P$, left steps rougher than none on the test's survey: the outer
  $\sqrt P$ is largest where the illumination is weakest, and multiplied the smoothed
  field's tails there node by node. $G P G$ ends every step with $G$, so the step is
  smooth whatever $P$ is, and stays positive semi-definite exactly because $G$ is
  symmetric; with $G$ of $\sigma/\sqrt 2$ it smooths by $\sigma$ where $P$ is even.
  Off by default, every existing run's bits unchanged.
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
  **The second run, with both** (the log's "GO_3D_OBS: the second inversion, the water held
  and the update tapered at the OBS", 2026-12-27): the update reached the rock (61% of its
  nodes moved by more than 1% in $v_p$) and brought the shallow $v_p$ and the $v_s$ at 1–2 km
  closer to the truth, but the deep $v_p$ went the wrong way (0.6% further over the rock),
  and from the third step one node 50 m under the seabed, 2.45 km from an OBS, set every
  step's size while it fell through the truth to $\lambda = 0$. A taper at the sources moves
  the cap to the next weak spot rather than removing it.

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
