# Notes on the adjoint run and gradients: exactness, the wavefield rebuilt backwards or inside a surface

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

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
