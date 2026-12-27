# Notes on the scheme: stencils, time dispersion, the free surface, interfaces, sources and receivers, 2D, slabs, speed

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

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

- **Order 8 is the default** (`config::default_courant`). With the time error kept,
  order 4 at $C = 0.85$ benefits from cancelling time and space errors; orders $\ge 8$ at
  0.85 are *worse* than order 4, and only beat it at $C \approx 0.3$–$0.5$, so 0.3 was the
  default until the time error was removed. Order 8 needs about 4.5 points per S wavelength
  for about 1% after ten wavelengths, where order 4 needs 8–9: about 3.4× less compute and
  5.5× less memory. Time–space-optimised coefficients looked good for one speed in a von
  Neumann analysis and failed for other speeds, so they were not adopted. Details: the log.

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
