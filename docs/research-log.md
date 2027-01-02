# Research log

What we tried, what we measured and what we concluded, in order, as raw material for a paper
on this simulator. Each entry says how to reproduce it. Citations are keys of
[`references.bib`](references.bib), written `[@key]`. Math is LaTeX.

Notation: $v_p$, $v_s$ wave speeds; $h$ grid spacing; $\Delta t$ time step; $C$ the Courant
fraction, $\Delta t = C \, \Delta t_{\max}$; $f_0$ the wavelet's dominant frequency; points
per wavelength (ppw) count the shortest wavelength, $v_{\min} / (2.5 f_0)$.

---

## 2026-11-20 — Verification of the forward solver

**Setup.** Velocity–stress staggered grid [@virieux1986], fourth-order Taylor stencils
[@levander1988], leapfrog in time, CPML [@komatitsch2007] with the reflection coefficient of
[@collino2001], stress-imaging free surface [@levander1988; @graves1996].

**Tests** (`tests/physics.rs`, `just physics`), against closed-form solutions for a
homogeneous full space [@aki2002]:

- an explosion with moment rate $m_0 w(t)$, radial velocity
  $v_r = \frac{m_0}{4\pi\rho v_p^2}\big[\frac{w(\tau)}{r^2} + \frac{w'(\tau)}{v_p r}\big]$,
  $\tau = t - r/v_p$, at $r = 100$–$250$ m;
- a point force (Stokes' solution, differentiated in time) along, across and diagonal to it;
- the doubling of a vertically incident P wave at the free surface;
- absorbing-layer reflections, as the difference from a domain too large to reflect;
- reciprocity, $G_{ij}(\mathbf{x}_B, \mathbf{x}_A) = G_{ji}(\mathbf{x}_A, \mathbf{x}_B)$, in a
  layered model with a sphere, one end on the free surface;
- a 9 s run with water, soft sediment and a free surface, which must drain.

**Results, fourth order, $C = 0.85$:** explosion 0.7–1.6% L2 misfit, force 0.3–0.8%, free
surface 1.9%, layer reflection $1.5 \times 10^{-4}$ of the peak ($-76$ dB) without a free
surface, reciprocity $\le 10^{-6}$. The eighth-order results are in the 2026-11-20
accuracy entry below.

## 2026-11-20 — Interpolating receivers and spreading sources

Averaging two staggered values onto a node attenuates a wavenumber $k$ by
$\cos(kh/2)$: about 2% at eight ppw, which dominated the first misfits (2.5–3.7%). Cubic
weights $(-1, 9, 9, -1)/16$ cut them about threefold (force: 0.28–0.76%). Sources use the same
weights, so injection is the exact transpose of sampling.

## 2026-11-20 — A self-adjoint free surface

**Problem.** The first free surface reduced the $z$-derivatives of velocity next to the
surface to second order. That pair of operators is not the negative adjoint of the
stress-imaging operators, so the scheme no longer conserves a discrete energy there; the
free-surface misfit was 7.6%.

**Fix.** Mirror stresses oddly ($\sigma_{zz}$, $\sigma_{xz}$, $\sigma_{yz}$) and velocities
evenly across the surface. With the surface nodes carrying half-cell weights in the energy
inner product, the discrete operators are then negative adjoints for any stencil length, and
every stencil keeps its full order. The free-surface misfit fell to 1.9%. Values on the
surface plane stand for half a cell, so sources there are divided by $\tfrac12$; without that,
reciprocity with one end on the surface was off by exactly 2.

**Reproduce:** `swapping_source_and_receiver_gives_the_same_trace` (orders 4 and 8).

## 2026-11-20 — CPML instability along a free surface

**Observation.** With a soft layer ($v_p/v_s \approx 3.3$), a free surface and CPML side
layers, the field grew exponentially from about 2 s, starting in the layers' corners at the
surface, as [@festa2005] describe. With rigid walls instead of layers the energy stayed
bounded; a larger $\alpha$, $\kappa_{\max} = 4$ and a smaller $\Delta t$ did not help.

**Fix.** Damp every field in the side layers by $\exp(-p\, d\, \xi^3 \Delta t)$ per step, only
with a free surface, cf. the multiaxial PML [@mezafajardo2008]. Reflection against stability,
measured 9 nodes from the layer:

| Profile | $p$ | Reflection (% of peak) | Stable |
|---|---|---|---|
| $d$ | 0.1 | 0.23 | yes |
| $d\,\xi^2$ | 0.1 | 0.06–0.15 | yes |
| $d\,\xi^4$ | 0.05 | — | no |
| $d\,\xi^3$, side layers only | 0.2 | 0.07–0.18 | yes (chosen) |

**Reproduce:** `a_long_run_stays_stable_and_drains`; the `debug-instability` skill.

## 2026-11-20 — Stencil order and time step

**Question.** How much accuracy do longer staggered stencils buy, and at what cost?

**Theory.** For a plane wave in a homogeneous medium the scheme's dispersion relation is

$$
\sin\!\Big(\frac{\omega \Delta t}{2}\Big) = \frac{v \Delta t}{h} \sqrt{\sum_{i} K_i^2},
\qquad K_i = \sum_{n=1}^{L} c_n \sin\big((2n - 1) \tfrac{k_i h}{2}\big),
$$

for P and S alike (`python3 docs/analysis/dispersion.py` and `docs/analysis/time_space.py`
reproduce the numbers below). The leapfrog error makes waves fast and the spatial error makes them slow,
so at fourth order and $C = 0.85$ they partly cancel. Requiring the S group-velocity error to
stay below 0.5% in every direction (von Neumann analysis, $v_p/v_s = \sqrt3$, worst of axis and
diagonal):

| Taylor stencil | ppw at $C = 0.85$ | ppw at $C = 0.5$ | ppw at $C = 0.25$ |
|---|---|---|---|
| 4 points | 7.7 | 8.7 | 9.1 |
| 8 points | 7.0 | 4.6 | 4.9 |
| 16 points | 6.6 | 3.9 | 3.5 |

So longer stencils pay off only with a smaller time step, as [@liu2011] note: $2M$-th order in
space with second order in time is second order overall. Least-squares-optimised spatial
coefficients (in the manner of [@holberg1987]) gained 0.2–0.8 ppw at the 0.5% tolerance and did
worse at stricter ones. Coefficients fitted to
the time–space dispersion relation [@liu2011] reached 4.5 ppw at eighth order for the speed they
were fitted to, but needed 9.9 ppw at half that speed and failed for P waves on the same grid,
so they don't suit heterogeneous models.

**Measurement** (`studies/accuracy.rs`, `just accuracy`). L2 misfit against the closed-form
solutions at 300–1800 m, i.e. up to about ten dominant wavelengths:

| Waves, ppw | Order 4, $C = 0.85$ | Order 8, $C = 0.4$ | Order 8, $C = 0.3$ | Order 16, $C = 0.3$ |
|---|---|---|---|---|
| P, 4.0 | 19% | 8.5% | 5.2% | 5.8% |
| S, 3.5 | 47% | 6.4% | 7.1% | 2.4% |
| S, 4.6 | 15% | 2.3% | 1.3% | 1.4% |

Order 8 at $C = 0.85$ is *worse* than order 4 (40% for P). Order 4 needs about 8–9 ppw (at
$C = 0.5$; 0.83% at 9.2 ppw) for what order 8 at $C = 0.3$ does at 4.6 ppw (1.26%). With
measured speeds (Mcell/s on 4 cores: order 4, 220; 8, 160; 12, 130; 16, 105), the cost per
unit of physical volume and time,
$\propto h^{-4} \, \sum_n |c_n| \, / \, (C \cdot \text{speed})$, is 3.4 times higher for
order 4, and its memory, $\propto h^{-3}$, 5.5 times higher.

**Decision.** Eighth order at $C = 0.3$ is the default; order 4 keeps $C = 0.85$.

**At the default, the verification tests** improve about fivefold: explosion 0.11–0.26%,
force 0.07–0.18%. Two get worse:

- The free surface, 1.9% → 2.4%. Stress imaging is second order [@kristek2002] and is now the
  largest error in that test.
- Layer reflection, $1.5 \times 10^{-4}$ → $3.9 \times 10^{-4}$ ($-68$ dB) without a free
  surface, and $1.8 \times 10^{-3}$ → $2.1 \times 10^{-3}$ with one, as the longer stencils
  reach further across the layers' inner edge.

## 2026-11-20 — A research brief, checked

**What.** Another agent reviewed the literature for this simulator and ran its own von Neumann
analysis, ending in nine recommendations. Its references came from memory, so each one cited
here was checked on Crossref first. Its numbers reproduce exactly with
`docs/analysis/time_dispersion.py`, which reuses this repository's coefficients and dispersion
relation: ppw for 0.5% S group error of 4.8 at order 8, $C = 0.3$; 5.0, 4.0 and 3.6 at orders
8, 12 and 16 at $C = 0.85$ with the time error removed; 3.4 for eight-point least-squares
coefficients without time error.

**Verdicts.**

| Recommendation | Verdict |
|---|---|
| Remove leapfrog's time dispersion by transforms [@wang2015; @koene2018] | Confirmed on the 3D solver and adopted, opt-in (next entry). The largest gain. |
| Receiver interpolation as long as the stencil | Adopted (the entry after next). |
| Least-squares coefficients, once the time error is gone [@holberg1987] | Promising: about 0.1 of today's work by the analysis. Adopted as minimax coefficients (2026-11-20, optimised coefficients). |
| Sources and receivers between nodes [@hicks2002; @petersson2016] | Needed for FWI with real acquisition geometry. Open. |
| Volume-averaged material at interfaces | Needs the planar-interface test first. Open. |
| A free surface of the stencil's order, by summation-by-parts closures [@oreilly2017] | Taken to be the largest error in its test (2.4%); most of that turned out to be the test's reference (three entries on). Open; the most work. |
| Absorbing layers: tune at order 8; their transpose | The adjoint run's dot-product test (2026-11-20, the adjoint wavefield) measured the transpose: exact to round-off outside the layers, $1.4 \times 10^{-3}$ inside. Tuning is open. |
| Flush subnormals to zero | Can't be measured here (Apple silicon handles subnormals at full speed). Open for x86. |
| Verification: grid refinement, gradient Taylor tests | The dot-product test is done (the adjoint wavefield); Taylor tests belong with the gradients. |

The brief's caution that the transform pair might need amplitude factors from the paper turned
out unnecessary for this discretisation: the derivation in the next entry has none, and the 1D test agrees
to $10^{-8}$.

## 2026-11-20 — Removing time dispersion

**Question.** The previous entry kept $C = 0.3$ because leapfrog's time error, not the
stencil, limits orders $\ge 8$ at larger steps. Can that error be removed instead of made
small, as [@wang2015; @koene2018; @mittet2019] propose? The research brief (previous entry)
predicted it would cut today's work by 2–2.4× at order 8 and 4.5–6.7× at orders 12–16.

**Theory.** Every time derivative in a step is a centred difference over $\Delta t$. For a
signal $u^n = \hat u\, e^{i \omega n \Delta t}$ (at whatever half-step offset),

$$
\frac{u^{n+\frac12} - u^{n-\frac12}}{\Delta t} = i \omega' u^n,
\qquad \omega' = \frac{2}{\Delta t} \sin\frac{\omega \Delta t}{2}.
$$

Nothing else in a step depends on time: the medium, the stencil, the free surface's mirror
images and the operators by which sources enter are the same every step. So the stepped
wavefield at $\omega$ is the time-continuous (semi-discrete) one at $\omega'$, driven by the
injected samples' spectrum at $\omega$: $\hat u_{\Delta t}(\omega) = G(\omega')\, \hat s_{\Delta t}(\omega)$,
with $G$ the semi-discrete transfer function from source to receiver. Two transforms then
recover $G(\omega') S(\omega')$, the semi-discrete trace:

- before the run, inject samples with spectrum $\hat s_{\Delta t}(\omega) = S(\omega'(\omega))$;
- after it, read the trace's spectrum at $\omega'$ from the recorded one at
  $\omega = \frac{2}{\Delta t} \arcsin\frac{\omega' \Delta t}{2}$.

Two details matter. Phases are about $t = 0$, when the run starts at rest, so each signal
carries its first sample's time: forces enter at $n \Delta t$, moment tensors at
$(n + \frac12)\Delta t$, velocities are read at $(n + \frac12)\Delta t$ and stresses at
$(n + 1)\Delta t$. And the transform is exact wherever the update is a centred difference; the
CPML memory variables and the sponge are recursive filters of their own, so in the layers it
is approximate, which only affects waves being absorbed.

**Implementation** (`src/tdt.rs`, `[scheme] remove_time_dispersion`). Each transform is a real
linear map of a sampled signal: the spectrum at the warped frequencies by direct summation,
then the inverse DFT on a grid twice the signal's length, band-limited to twice the sources'
highest frequency (5 $f_0$, where a Ricker spectrum is $10^{-9}$ of its peak). It costs
$O(N \cdot N_\omega)$ per trace with $N_\omega \approx 10 f_0 T$ a few hundred, which doesn't
show in the run time. The transpose is provided, for adjoint sources.

**Tests.** A 1D staggered velocity–stress run timed like the solver, at $C = 0.9$, against
the same run at $C = 0.1$ (both transformed): 24% of the peak apart without the transform,
$1.1 \times 10^{-8}$ with it. Warping then un-warping a Ricker wavelet gives it back to
$8 \times 10^{-9}$; the transpose passes a dot-product test to $10^{-10}$.

**Measurement** (`just accuracy`, `removing_time_dispersion`, with the stencil-matched
receivers of the entry after this one). L2 misfit at 1800 m, about ten wavelengths, against
the closed-form solutions; "+ T" is $C = 0.85$ with the transform:

| Order | P 4.0 ppw: $C = 0.3$ | + T | S 3.5: $C = 0.3$ | + T | S 3.9: $C = 0.3$ | + T | S 4.6: $C = 0.3$ | + T |
|---|---|---|---|---|---|---|---|---|
| 4 | 33% | 38% | 62% | 64% | 44% | 46% | 26% | 27% |
| 8 | 4.8% | 4.0% | 7.1% | 8.8% | 2.9% | 3.9% | 1.26% | 1.21% |
| 12 | 5.5% | 2.9% | 2.5% | 2.0% | 1.9% | 0.63% | 1.46% | 0.17% |
| 16 | 5.5% | 2.9% | 2.4% | 0.69% | 1.9% | 0.19% | 1.43% | 0.12% |

- Order 8 with the transform matches order 8 at $C = 0.3$ at 4.6 ppw, in 2.8 times fewer
  steps. On the coarsest grids it is up to 1.3 times worse, as the von Neumann analysis
  predicts (5.0 against 4.8 ppw for 0.5%): at $C = 0.3$ the time error, which speeds waves
  up, still cancels part of the spatial error, which slows them down.
- At $C = 0.3$, orders 12 and 16 were limited by the time error. Without it they are 8–12
  times more accurate than the default at 4.6 ppw. Per unit volume and time, with the
  measured speeds, their steps cost 0.45 and 0.57 of the default's, so for the default's
  accuracy at 4.6 ppw (1.26%), order 12 at 3.9 ppw gives 0.63% for 0.23 of its compute and
  0.61 of its memory, and order 16 at 3.5 ppw 0.69% for 0.19 and 0.44. The brief predicted
  0.22 and 0.18.
- $C = 0.95$ gives the same misfits to within 0.06 points, for 11% fewer steps.
- Order 4 gets worse, as predicted: its time and space errors cancelled.
- Limiting the plain traces to the transform's band changes nothing (the same misfits to
  0.07 points), so the gain is the warp's, not the filter's. The transform's own cost doesn't
  show in the measured speeds.
- With the cubic receivers, the transformed P misfits stopped at 3.6% for orders 12 and 16;
  the cubic was what limited them near the source (next entry).

A first try at a 4.0 ppw grid ($h = 17.32$ m) gave 26–33% at 300 and 1500 m for every order
and every time step: the spacing didn't divide the distances, and receivers snapped to nodes
up to 6.9 m (0.4 h) from where they belonged. That is the brief's point about sources and
receivers between nodes, measured by accident; the study now uses $h = 300/17$ m.

**Physics test** (`removing_time_dispersion_allows_a_large_time_step`). The point force
against Stokes' solution at $C = 0.85$ with the transform: 0.001–0.008%, against 0.03–0.09%
at $C = 0.3$ without it. On that grid (6.9 ppw) the time error dominated even at 0.3.

**Decision.** The transform is in, behind `[scheme] remove_time_dispersion = true`, which
also makes 0.85 the default Courant fraction. Not yet the default: the adjoint run must first
apply the transposed transform to the residuals (`Simulation::trace_warp`), and snapshots
stay warped. With it, the best settings for waveform fits become order 12–16 at 3.5–4 ppw.

**Reproduce:** `cargo test --release --lib tdt`; `removes_the_time_error_of_a_staggered_run`;
`just accuracy`; `python3 docs/analysis/time_dispersion.py` for the predictions.

## 2026-11-20 — Receiver interpolation as long as the stencil

**Question.** Reading a staggered value at a node with the cubic $(-1, 9, 9, -1)/16$ keeps
$R(kh) = \sum_n 2 w_n \cos\big((n - \tfrac12) kh\big)$ of a wave's amplitude: it loses 7.6%
at 4.5 ppw and 18.6% at 3.5 (`docs/analysis/time_dispersion.py`), and a source, its
transpose, loses as much again. The brief suggested that this, not dispersion, held back the
longer stencils' P misfits.

**Change.** $2L$-point Lagrange weights, $L$ the stencil's half-length: order 4 keeps the
cubic, order 8 uses $(-5, 49, -245, 1225, 1225, -245, 49, -5)/2048$ (1.0% lost at 4.5 ppw),
and fewer points near the edges of the grid. Folding about the free surface is unchanged, and
sources stay the transpose of receivers.

**Results.** Physics tests at order 8: explosion 0.11–0.26% → 0.07–0.19%, point force
0.07–0.18% → 0.03–0.09%; the free surface (2.40%) and the absorbing layers are unchanged;
reciprocity $1.5 \times 10^{-6}$ → $1.9 \times 10^{-6}$, more terms of single-precision
round-off. In the accuracy study, P at 4.0 ppw, where $v_x$ is interpolated along the path:

| | 300 m, cubic | 300 m, matched | 1800 m, cubic | 1800 m, matched |
|---|---|---|---|---|
| Order 8, $C = 0.3$ | 2.16% | 0.76% | 5.20% | 4.75% |
| Order 16, $C = 0.3$ | 2.22% | 0.81% | 5.84% | 5.47% |
| Order 12, $C = 0.85$ + transform | 1.86% | 0.07% | 3.59% | 2.91% |
| Order 16, $C = 0.85$ + transform | 1.87% | 0.03% | 3.59% | 2.91% |

The S misfits did not change: the S test reads $v_y$ across the path, where the field hardly
varies along $y$. Near the source the cubic was the largest error; far away, dispersion is.

**Decision.** Adopted. The order-4 baselines are untouched (the cubic is its $2L$-point
interpolation).

**Reproduce:** `just physics`; `just accuracy`; `interpolation_matches_the_stencil`.

## 2026-11-20 — Time dispersion removed by default, and the free-surface test's floor

**Decision.** The time-dispersion transform is the default (`remove_time_dispersion = true`,
$C = 0.85$), with `false` to opt out. The adjoint run needs the transposed transform on
residuals of finished traces; the dot-product test of the adjoint run steps the solver
directly and is unaffected.

**The paper.** Checked against [@koene2018]'s text (sections 2–5): our pair is its
eqs. 13–17, the source warped with $\sin$ and the traces with $\arcsin$, no amplitude factors,
zero-padded to twice the length. It doesn't discuss the time origin or staggered time stamps,
absorbing layers, or adjoints; it criticises [@wang2015] for using the inverse transform's
adjoint as the forward one. Here that adjoint serves only as the adjoint source, where it is
the exact transpose of the data operator.

**Physics tests**, order 8, before (time error kept, $C = 0.3$) and after (removed,
$C = 0.85$):

| Test | Before | After |
|---|---|---|
| Explosion against the analytic solution | 0.07–0.19% | 0.002–0.006% |
| Point force against Stokes' solution | 0.03–0.09% | 0.001–0.008% |
| Free-surface P doubling | 2.40% | 2.53% |
| Layer reflection, without / with a free surface | $3.9 \times 10^{-4}$ / $2.1 \times 10^{-3}$ | $1.7 \times 10^{-4}$ / $1.9 \times 10^{-3}$ |
| Reciprocity (orders 4 and 8) | $\le 1.9 \times 10^{-6}$ | $\le 6.9 \times 10^{-7}$ |
| 9 s soft-sediment run, left of its peak | $\le 3.0 \times 10^{-6}$ | $\le 3.0 \times 10^{-6}$ |

Everything improves except the free surface, and the 9 s run with CPML, the sponge and a
free surface stays stable at $C = 0.85$ for order 8.

**The free-surface test's floor.** Why did it get worse? Run on finer grids
(`free_surface_on_finer_grids` in `just accuracy`), its misfit hardly moves:

| $h$ | Order 8, removed | Order 8, kept ($C = 0.3$) | Order 16, removed |
|---|---|---|---|
| 10 m | 2.53% | 2.40% | 2.52% |
| 7.5 m | 2.37% | 2.29% | 2.36% |
| 5 m | 2.26% | 2.23% | 2.26% |

A fit of $R + c\,h^2$ to either column gives $R = 2.17\%$, the same for both, and
predicts the 7.5 m row to 0.01 points. That floor is the reference's: it doubles the incident
P wave as if it were plane, and a spherical wave from 300 m below, 1.5 dominant wavelengths,
is not. The scheme's own
free-surface error is the rest, about 0.36% at $h = 10$ m (8 ppw for P) with the time error
removed and 0.23% with it kept, where the leapfrog error partly cancels it. The test's
tolerance moves from 2.5% to 2.6%, with both numbers in its doc comment. Earlier entries
called stress imaging the largest error in its test; it isn't, and a higher-order free
surface is less urgent than thought. Measuring it needs an exact reference: Lamb's problem.

**Reproduce:** `just physics`; `free_surface_on_finer_grids` in `just accuracy`.

## 2026-11-20 — Optimised coefficients

**Question.** Least-squares coefficients gained only 0.2–0.8 ppw while the time error
remained (2026-11-20, stencil order and time step). With the time error removed, the brief's
analysis predicted eight-point least-squares coefficients would need 3.4 ppw where Taylor's
need 5.0. Do optimised coefficients pay off in 3D runs?

**Criterion.** With the time error removed the trace's error is the spatial one, and for a
plane wave it is a phase error: the operator gives
$K(\xi) = 2 \sum_n c_n \sin\big((2n-1)\xi/2\big)$ for $\xi = kh$ along each axis, and over a
distance $D$ a wave's phase is off by $(\lvert\mathbf K\rvert - \lvert\mathbf k\rvert h)\,D/h$.
So the design minimises the largest phase error per node,
$\max \big\lvert \lvert\mathbf K\rvert - \lvert\mathbf k\rvert h \big\rvert$, over every direction
(91 sampled from axis to diagonal; the error is symmetric under permutations and sign
changes) and every $\lvert\mathbf k\rvert h$ up to the band $\beta = 2\pi/\text{ppw}$ of the run's
shortest wavelength, linearised as $\sum_i d_i\, \delta(\xi d_i)$ with
$\delta(x) = K(x) - x$, which makes it a linear minimax problem. Consistency,
$\sum_n (2n-1)\, c_n = 1$, is kept, so linear functions stay exact. Lawson's algorithm
[@rice1968] solves it; [@holberg1987] bounded the group-velocity error the same way, and
[@zhang2013; @liu2014] optimise staggered operators in related ways. The receivers'
interpolation weights get the same treatment for their amplitude error.

**First try: plain minimax over the run's band.** S misfits fell five- to tenfold, but P
became far worse: on the P test's grids S has only 2.3 ppw, the band was nearly $\pi$, and
the evenly spread error spoiled every wavenumber (order 8, P at 4.0 ppw: 78% against Taylor's
4.0%).

**Two fixes, measured** (`optimised_coefficients` in `just accuracy`, misfit at 1800 m;
Taylor in brackets):

- *Cap the error and shrink the band.* With at most $10^{-3}$ per node, P recovered (order
  8, 4.0 ppw: 4.6%) but stayed worse near the source: at 4.0 ppw, 0.85–1.9% at 300 m against
  Taylor's 0.03–0.46%. A uniform $10^{-3}$ per node is already 1.5% after 15 nodes. $3 \times 10^{-4}$ and
  $10^{-4}$ helped further; $10^{-4}$ was chosen.
- *Weight towards long waves.* An equiripple error reaches the dominant frequency and the P
  waves, where Taylor's error is nearly zero. Weighting the error by $(\xi/\beta)^{-p}$, with
  the cap at the band's edge:

| | Taylor | $p = 0$ | $p = 1$ | $p = 2$ |
|---|---|---|---|---|
| S 3.0 ppw, order 8 / 12 / 16 | 19.5 / 6.5 / 2.9% | 5.4 / 0.72 / 0.38% | 5.8 / 0.75 / 0.39% | 7.3 / 0.89 / 0.42% |
| S 3.5 ppw, order 8 / 12 / 16 | 8.8 / 2.0 / 0.69% | 1.4 / 0.25 / 0.14% | 1.6 / 0.26 / 0.15% | 2.1 / 0.28 / 0.15% |
| P 4.0 ppw, order 8 / 12 / 16 | 4.0 / 2.9 / 2.9% | 3.0 / 3.1 / 3.1% | 3.0 / 3.1 / 3.0% | 3.0 / 3.0 / 2.9% |
| P at 300 m, 4.0 ppw, order 8 / 12 / 16 | 0.46 / 0.07 / 0.03% | 0.11 / 0.14 / 0.20% | 0.09 / 0.08 / 0.09% | 0.08 / 0.04 / 0.04% |
| Explosion physics test (fine grid) | 0.002–0.006% | 0.016–0.021% | 0.009–0.013% | 0.005–0.007% |

$p = 2$ gives up a little at the band's edge (S at 3.0 ppw, order 8) for long waves that are
as good as Taylor's; nothing measured is worse than Taylor's beyond noise. The common floor
of about 3% for P at 1800 m, shared by Taylor's orders 12 and 16, is not dispersion; probably
the narrow domain's side layers at grazing incidence.

**The design** at $p = 2$ (`optimised_coefficients_beat_taylor_over_their_band`): largest
phase error per node over all directions, Taylor → optimised, order 8 at $\beta = 1.8$ (3.5
ppw): $1.3 \times 10^{-2}$ → $4.8 \times 10^{-4}$; order 12 at 2.0: $8.9 \times 10^{-3}$ →
$6.4 \times 10^{-5}$; order 16 at 2.4: $3.0 \times 10^{-2}$ → $1.3 \times 10^{-4}$.
Interpolation errors fall 10–60-fold. $\sum_n \lvert c_n\rvert$ rises 4–6%, and the time step
falls as much.

**Results** at $p = 2$, $10^{-4}$, misfit at 1800 m (Taylor → optimised):

| Waves, ppw | Order 8 | Order 12 | Order 16 |
|---|---|---|---|
| S, 3.0 | 19% → 7.3% | 6.5% → 0.89% | 2.9% → 0.42% |
| S, 3.5 | 8.8% → 2.1% | 2.0% → 0.28% | 0.69% → 0.15% |
| S, 3.9 | 3.9% → 0.61% | 0.63% → 0.13% | 0.19% → 0.11% |
| S, 4.6 | 1.2% → 0.19% | 0.17% → 0.12% | 0.12% → 0.12% |
| P, 2.9 | 19% → 7.8% | 6.9% → 1.7% | 3.5% → 1.4% |
| P, 3.5 | 7.8% → 2.8% | 2.8% → 2.2% | 2.2% → 2.2% |
| P, 4.0 | 4.0% → 3.0% | 2.9% → 3.0% | 2.9% → 2.9% |

Order 12 at 3.0 ppw (0.89%) beats order 8 with Taylor coefficients at 4.6 (1.2%), for about
a quarter of the compute and 0.28 of the memory. Physics tests, Taylor → optimised: explosion
0.002–0.006% → 0.005–0.007% (the one that got worse, on a grid where Taylor is nearly exact
for these waves), point force 0.001–0.008% → 0.001–0.005%, free surface 2.53% → 2.52%, layers
unchanged, reciprocity $\le 6.9$ → $7.9 \times 10^{-7}$; the 9 s run stays stable (any
coefficients keep the scheme self-adjoint).

**Decision.** Optimised coefficients are the default (`coefficients = "optimised"`,
`"taylor"` to opt out), with $p = 2$ and a cap of $10^{-4}$ per node. The band follows the
model's slowest wave, so an inversion must pin it (`optimised_for`) or the operator would
change between iterations.

**Reproduce:** `cargo test --release --lib fd::`; `optimised_coefficients` in
`just accuracy`; `just physics`.
## 2026-11-20 — The adjoint wavefield by running the solver backwards

**Question.** Can the forward solver, stepped in reversed order, be the exact transpose of the
discrete forward run (the discretise-then-optimise adjoint), rather than only a discretisation
of the continuous adjoint equations [@tarantola1984; @tromp2005; @fichtner2006]? And where does
it stop being one?

**Theory.** One forward step $n$ is

$$
v^{n+\frac12} = v^{n-\frac12} + B D \sigma^{n} + B f^{n}, \qquad
\sigma^{n+1} = \sigma^{n} + M D' v^{n+\frac12} + g^{n},
$$

with $B = \Delta t/\rho$, $M = \Delta t\, C$ and $D' = -W_\sigma^{-1} D^{T} W_v$, where $W$ holds
each value's cell volume (half a cell on the free surface): the staggered derivatives are
negative adjoints, which is also what makes the scheme conserve energy (2026-11-20, the
self-adjoint free surface). Scaling the rows by $W B^{-1}$ and $W M^{-1}$ makes the stepping
symmetric except for the time differences, which transposing turns round. The adjoint
variables obey

$$
\lambda_v^{n+\frac12} = \lambda_v^{n+\frac32} - B D \lambda_\sigma^{n+1} + B W_v^{-1} r_v^{n},
\qquad
\lambda_\sigma^{n} = \lambda_\sigma^{n+1} - M D' \lambda_v^{n+\frac12} + M W_\sigma^{-1} r_\sigma^{n},
$$

with $r = R^{T} \delta$ the residuals $\delta$ spread by the transposed receivers. With
$\tilde v = \lambda_v$ and $\tilde \sigma = -\lambda_\sigma$ this is the forward step taken
backwards: adjoint step $m = N - 1 - n$ reads $\tilde\sigma^{n+1}$ and writes
$\tilde v^{n+\frac12}$, then $\tilde\sigma^{n}$. So

- a velocity residual recorded after forward step $n$ enters during adjoint step $m$ as a
  unit force, $B W_v^{-1} R^{T}$: exactly a force source's operator;
- a pressure residual, which the forward run read from $\sigma^{n+1}$, enters one adjoint step
  earlier as an isotropic stress source $-M W_\sigma^{-1} R^{T} = \Delta t\, K / V$ per unit
  ($K = \lambda + \tfrac23 \mu$; on the free surface the plane-stress modulus loads
  $\sigma_{xx}$ and $\sigma_{yy}$ over half a cell, and $\sigma_{zz}$ not at all). A pressure
  sample from the last forward step is the adjoint run's initial state;
- after adjoint step $m$ the adjoint velocities pair with the forward velocities at
  $(n + \tfrac12)\Delta t$ and the adjoint stresses with the forward stresses at $n\,\Delta t$,
  which is what the gradients will correlate.

Receivers recording every $k$-th step transpose to injecting at those steps only.

**Test** (`tests/physics.rs`). A dot-product test, $\langle F w, \tilde d \rangle = \langle w,
F^{T} \tilde d \rangle$, in the reciprocity test's model (two layers, a sphere, a free surface):
a force history $w$ at 200 m depth, recorded in $v_x$, $v_y$, $v_z$ and $p$ at five receivers
(one on the free surface, one a node below it, where the stresses' mirror images reach),
0.5 s (about 1300 steps). $F^{T}\tilde d$ is the adjoint velocity
read at the source, along the force, after each adjoint step.

Two lessons about the test itself. With residuals of random sign, the four receivers' pressure
terms summed to a fiftieth of their size, so round-off in each (agreeing to $10^{-7}$ to
$4 \times 10^{-6}$ per receiver) showed as $10^{-4}$ in the total. And pressure, in Pa,
outweighs velocity by about $10^{6}$, so velocity hardly counted. The residuals are therefore
the data times random positive weights, divided by each component's $\|d_c\|^2$: every term
is positive and every component counts equally.

**Results.** $|\langle F w, \tilde d\rangle - \langle w, F^T \tilde d\rangle| /
\langle F w, \tilde d\rangle$:

| Walls | Signals | Order 4 | Order 8 |
|---|---|---|---|
| Rigid, free surface | white noise, every step | $4.6 \times 10^{-8}$ | $7.0 \times 10^{-8}$ |
| CPML and sponge, free surface | band-limited (12 Hz), every 2nd step | $2.3 \times 10^{-8}$ | $6.6 \times 10^{-8}$ |
| CPML all round | white noise, every step | $4.2 \times 10^{-8}$ | $8.3 \times 10^{-8}$ |

(With four receivers, none a node below the surface, the numbers were similar, but leaving
out the mirroring of the adjoint's initial pressure state went unnoticed; with the fifth it
gives $2.4 \times 10^{-7}$ to $2.8 \times 10^{-6}$, so the test now fails above
$1.5 \times 10^{-7}$.)

That is single-precision round-off: the time-reversed solver is the transpose of the forward
run, in every component, at the free surface and with decimated recording. The CPML and the
sponge are not self-adjoint in themselves, yet seen from outside the layers they are to this
precision. Inside a layer they are not. With the receivers moved into the top layer (no free
surface, order 4): $1.4 \times 10^{-3}$ at its outer edge, $4.1 \times 10^{-4}$ at 40 m,
$2.3 \times 10^{-4}$ at 80 m, and $9.9 \times 10^{-7}$ at 100 m, the first node outside it
($1.2 \times 10^{-6}$ at order 8), where $v_z$ is still interpolated from a value half a
node inside. The same at a side layer, where the sponge damps too: with one surface receiver
on the first node outside it, $2.8 \times 10^{-5}$ (order 4), and $3.9 \times 10^{-8}$ a node
further in.

**Decision.** The adjoint is the forward solver run backwards (`src/adjoint.rs`), with no
separate adjoint kernels to keep in step with the forward ones. Receivers belong outside the
layers (`check` warns), and velocity receivers a node clear of them:
`Simulation::receivers_next_to_layers` counts those that aren't, and `gradient` warns. A
plain forward run isn't warned: its traces hardly change, and the examples' end receivers sit
there.

**Reproduce:** `the_adjoint_run_is_the_transpose_of_the_forward_run`, in `just physics`.

## 2026-11-20 — Gradients with respect to ρ, λ and μ

**Question.** The gradient of a misfit with respect to the model, exact for the discrete
forward run rather than for the wave equation, so that what it gets wrong can later be put
down to the physics and the reconstruction of the forward field, not to the adjoint.

**Theory.** Write the forward step as two equations,
$v^{n+\frac12} - v^{n-\frac12} = B\,(D\sigma^{n} + f^{n})$ and
$\sigma^{n+1} - \sigma^{n} = M e^{n+\frac12} + g^{n}$, with $e = D'v$ the strain rate the stress
update applies the stiffness to. Their Lagrange multipliers follow from the weighted adjoint of
the previous entry: $\hat\lambda_v = W B^{-1} \tilde v$ and $\hat\lambda_\sigma = -W \tilde\varepsilon$,
where the adjoint strain

$$
\tilde\varepsilon^{n} = \tilde\varepsilon^{n+1} + D'\tilde v^{n+\frac12} - W^{-1} r_\sigma^{n},
\qquad \tilde\varepsilon^{N} = -W^{-1} r_\sigma^{N},
$$

sums the adjoint strain rates backwards, with the pressure residuals ($-W^{-1} r_\sigma = \delta /
(3W)$ on the normal components); the adjoint stress is $\tilde\sigma = M\tilde\varepsilon$. Since
the forward equations hold, the derivative of the misfit is that of the Lagrangian with respect
to the material alone:

$$
\frac{\partial\chi}{\partial B} = \sum_n \frac{W\, \tilde v^{n+\frac12}\,(v^{n+\frac12} - v^{n-\frac12})}{B^{2}},
\qquad
\frac{\partial\chi}{\partial M} = -\sum_n W\, \tilde\varepsilon^{n+1} \otimes e^{n+\frac12},
$$

the zero-lag correlations of the density and stiffness kernels [@tromp2005; @fichtner2006;
@fichtner2011]. Forces drop out of the first because they enter as $B f$; moment tensors don't
involve the material. The chain rule then goes through the material averaging: $B = 2\Delta t /
(\rho_1 + \rho_2)$, so each node gets $-W \sum_n \tilde v \,\Delta v / (2\Delta t)$; $l2m =
\Delta t(\lambda + 2\mu)$ and $lam = \Delta t\,\lambda$ at the nodes; the shear moduli are
$\Delta t$ times the harmonic mean $H$ of four nodes' $\mu$, $\partial H / \partial \mu_q = H^2 /
(4\mu_q^2)$, once for every slot the node fills (on the grid's last planes the averaging
clamps the missing neighbours, so a node can fill two or four); on the free surface $\sigma_{xx}$ and $\sigma_{yy}$ use the plane-stress $a = l2m -
lam^2/l2m$ and $b = lam - lam^2/l2m$. The velocity parametrisation follows from
$\lambda = \rho(v_p^2 - 2v_s^2)$, $\mu = \rho v_s^2$.

The adjoint strain is summed rather than recovered from the adjoint stress as
$M^{-1}\tilde\sigma$: $M$ is singular in fluids, and its inverse cancels digits where
$\mu \ll \lambda$.

Where this is not the exact gradient, besides inside the layers:

- At a fluid node next to solid ones, $H$ has a kink in that node's $\mu$ (0 for $\mu \le 0$,
  $\approx 4\mu/k$ above, $k$ the slots it fills), so $\partial\chi/\partial\mu$ there is
  one-sided; `Gradient::mu` reports the part through the normal stresses. The $v_s$
  gradient is exact: $\mu = \rho v_s^2$ smooths the kink out.
- With a free surface the sponge damps the fields after the stress update, so the stored
  velocities the strain rates are taken from are damped where the update's were not, and it
  also reaches the values half a node outside the side layers. Within a stencil's reach of
  the layers' inner edge its factors differ from 1 by $10^{-7}$ to $2 \times 10^{-3}$, and
  enter through the outer stencil coefficients: about $10^{-6}$ in the gradient near the
  layers, below what finite differences resolve.
- Velocity receivers on the first node outside a layer read a damped value (previous entry).

**Forward field.** The correlations need the forward velocities backwards in time. Here they
are replayed from checkpoints of the solver's state (fields and CPML memory) every $K$ steps,
$K = \lceil\sqrt{3N}\rceil$ by default, which about minimises the checkpoints plus one
segment's velocities. The replay is bit for bit (the updates don't depend on how rayon
splits the work), so it adds no error: a baseline for the boundary-value reconstruction to be
measured against. It costs one more forward run.

**Test** (`tests/physics.rs`). A free surface, two layers and a sphere; a force and an
explosion; ten receivers (eight on the surface) recording $v_x$, $v_y$, $v_z$ and $p$ every
second step for 0.35 s; the misfit $\tfrac12 \sum_c \|d_c - d_c^{obs}\|^2 / \|d_c^{obs}\|^2$
against data from a different sphere. Each of $v_p$, $v_s$ and $\rho$ is perturbed as
$m(1 + h u)$ with $u$ uniform in $[-1, 1]$ at every node outside the layers ($v_p$ only below
the fastest, which sets $\Delta t$ and the layers' damping), and the central difference of the
misfit compared with the gradient's prediction.

**Results.** The plain central differences converge on the gradient exactly as $h^2$: for
$v_p$ at order 4 they are off by 12.8%, 3.2%, 0.79% and 0.18% at $h = 1.6\times10^{-2}$,
$8\times10^{-3}$, $4\times10^{-3}$ and $2\times10^{-3}$, then single-precision round-off takes
over (0.1% at $10^{-3}$ and below). Richardson's extrapolation from $h = 1.6\times10^{-2}$ and
$8 \times 10^{-3}$ removes the $h^2$ term:

| Perturbed | Misfit | Order 4 | Order 8 |
|---|---|---|---|
| every node | all components | $v_p$ $1.7\times10^{-4}$, $v_s$ $1.6\times10^{-6}$, $\rho$ $1.5\times10^{-5}$ | $6.5\times10^{-5}$, $5.8\times10^{-6}$, $1.2\times10^{-5}$ |
| the free surface only | all components | $1.5\times10^{-5}$, $1.2\times10^{-4}$, $2.9\times10^{-6}$ | $2.8\times10^{-4}$, $7.3\times10^{-7}$, $1.0\times10^{-5}$ |
| every node | pressure only | $4.2\times10^{-5}$, $3.2\times10^{-4}$, $1.4\times10^{-5}$ | $1.1\times10^{-4}$, $9.9\times10^{-5}$, $3.4\times10^{-6}$ |

A second model (`the_gradient_matches_finite_differences_with_walls_and_water`) covers what
the first leaves out: rigid walls, so that every node is perturbed, the last ones whose
neighbours the averaging clamps included; spacing $11 \times 12 \times 10.5$ m; a water layer
under the free surface; a double couple; every third step recorded. Extrapolated: $v_p$
$4.6 \times 10^{-5}$, $v_s$ $8.9 \times 10^{-7}$, $\rho$ $2.2 \times 10^{-4}$ (the plain
differences for $\rho$ were 44% off). Perturbing only the water layer, $\rho$ agrees to
$2.7 \times 10^{-5}$ and $v_p$ to $1.6 \times 10^{-4}$; only the outermost planes, the plain
difference at $h = 8 \times 10^{-3}$ to $1.1 \times 10^{-4}$–$4.6 \times 10^{-4}$, where
round-off already dominates.

What is left is the extrapolation's own error ($h^4$ terms where the misfit is most nonlinear:
$v_s$ with pressure alone, whose plain differences were 95% off) and round-off, which weighs
most where the predicted change is small. Nothing suggests an error in the gradient at the
$10^{-4}$ level, at the free surface, in fluids, at the grid's edges, through the pressure
residuals, or through the force's buoyancy. A review did find one: listing a component twice
(`p` twice) back-propagated both copies but put only the first into the adjoint strain, which
gave the $v_p$ direction the wrong sign; set-up now refuses duplicates.

**Cost.** On `examples/explosion.toml` (101 × 101 × 67 nodes, 1510 steps, a sphere in the
observed model) a gradient took 4.9 times a forward run (111 s against 23 s on 4 cores): the
forward run, its replay, the adjoint run and two strain-rate passes per step. It held at most
1.91 GiB against the forward run's 0.08 GiB: 1.66 GiB of checkpoints (every 68 steps) and one
segment's velocities, about $2\sqrt{27 N}$ padded arrays and growing as $\sqrt{N}$, and the
rest for the second solver, the strains and the sums. `examples/layered.toml` (4456 steps)
would need over 6 GiB, which is what reconstructing the forward field instead would save. (Both
examples' end receivers sit on the first node outside the layers, so `gradient` warns about
2 receivers there.)

**Decision.** `gradient::gradient` computes $\partial\chi/\partial\rho$, $\partial\chi/\partial
\lambda$ and $\partial\chi/\partial\mu$ at the nodes (and $v_p$, $v_s$, $\rho$ through
`Gradient::velocities`) with checkpointed replay. Inside the absorbing layers the strain rates
leave out the CPML and the layers aren't self-adjoint, so the gradient there is approximate;
models are usually held fixed there anyway.

**Reproduce:** `the_gradient_matches_finite_differences` and
`the_gradient_matches_finite_differences_with_walls_and_water`, in `just physics`. The
restricted rows and checks came from the same tests with the perturbation restricted ($k = 0$,
$k \le 2$, the outermost planes) or the velocity components' weights set to zero. The cost: `just run` of the example with a sphere
added and `dt = 5.3e-4`, then `just gradient` of the example itself against it.
## 2026-11-20 — The adjoint and gradients with the new defaults

**Question.** The adjoint run and the gradients (previous two entries) were built with Taylor
coefficients at $C = 0.3$ and cubic receivers, in parallel with the transform, the optimised
coefficients and the stencil-length receivers. Are they still exact with all of these?

**The transform.** With the time error removed, the run maps the model to $d = W\,u(m)$: the
samples $u$ the solver records, from pre-warped sources, un-warped by the linear map $W$
(`Warp`). A misfit of $d$ has the derivative $W^{T} r$ with respect to $u$, $r$ being its
derivative with respect to $d$. So `gradient` un-warps the traces after its forward run, as
`run` does (the misfit is then of the same traces as observed data written by `run`), and
`Simulation::recorded_residuals` applies $W^{T}$ before the adjoint run injects the
residuals. The gradient is that of the whole discrete map, transforms included.
[@koene2018] don't treat adjoints; [@wang2015]'s use of the inverse transform's adjoint as
the forward transform, which they criticise, is a different thing.

**Optimised coefficients** follow the model's slowest wave, which a finite-difference check
perturbs, so the operator would change with the model. The checks pin `optimised_for`, and
`Simulation::with_model` warns when it isn't.

**Receivers next to the layers.** At first the dot-product test failed at order 8 with CPML
along a free surface: $2.4 \times 10^{-7}$ against $1.5 \times 10^{-7}$; over six seeds
$2 \times 10^{-7}$ to $1.2 \times 10^{-6}$ (Taylor coefficients $4.7 \times 10^{-8}$ to
$5.9 \times 10^{-7}$), against $2$–$5 \times 10^{-8}$ at order 4. Turning the sponge off left
$1.5 \times 10^{-7}$. It looked like the layers, which aren't self-adjoint, leaking through
the longer stencil. It was one receiver, 120 m from a side (node 12, two nodes past the
10-node layer): the cubic read nodes 10–13, eight-point interpolation reads 8–15, two of
them damped. `Simulation::receivers_next_to_layers` named it once the test asserted there
were none; moved to 140 m, that case gives $4.7 \times 10^{-9}$. The gradient check's
receiver line, from 100 m with 8-node layers, had the same problem and now starts at 120 m.

**Results**, extrapolated finite differences against the gradient ($v_p$ / $v_s$ / $\rho$):

| Check | Before: Taylor, $C = 0.3$, cubic | After: defaults |
|---|---|---|
| Dot product, worst of six cases | $8.3 \times 10^{-8}$ | $7.0 \times 10^{-8}$ |
| Gradient, order 4 | $1.7 \times 10^{-4}$ / $1.6 \times 10^{-6}$ / $1.5 \times 10^{-5}$ | $2.8 \times 10^{-4}$ / $2.1 \times 10^{-5}$ / $4.4 \times 10^{-5}$ |
| Gradient, order 8 | $6.5 \times 10^{-5}$ / $5.8 \times 10^{-6}$ / $1.2 \times 10^{-5}$ | $3.9 \times 10^{-6}$ / $1.0 \times 10^{-5}$ / $1.6 \times 10^{-5}$ |
| Walls and water (Taylor coefficients) | $4.6 \times 10^{-5}$ / $8.9 \times 10^{-7}$ / $2.2 \times 10^{-4}$ | $6.4 \times 10^{-5}$ / $1.2 \times 10^{-5}$ / $1.6 \times 10^{-4}$ |

The receiver line moved, so the directional derivatives differ; order 4's $v_p$ one is small
($4.5 \times 10^{-5}$; plain differences 68% off), which is why it sits near the limit. With
optimised coefficients the walls-and-water $\rho$ extrapolates to $6.0 \times 10^{-4}$: its
plain differences are 61% and 15% off, falling fourfold, and smaller steps drown in
round-off ($v_p$ goes from $4.0 \times 10^{-5}$ at $h = 1.6 \times 10^{-2}$ to
$5.2 \times 10^{-4}$ at half that), so that is the finite difference's limit at this model's
small $\rho$ gradient. That check is about the geometry (rigid walls, uneven spacing, water)
and runs with Taylor coefficients; the first one covers optimised ones.

**Decision.** The adjoint and gradients are exact with the defaults; no tolerance changed.
The checks refuse receivers next to the layers, so they can't drift into measuring them.

**Reproduce:** `just physics` (`the_adjoint_run_is_the_transpose_of_the_forward_run`,
`the_gradient_matches_finite_differences*`).


## 2026-11-20 — A gradient run's memory, counted beforehand

**Question.** `run` and `check` refuse runs that won't fit, but `gradient` checked only the
forward run's memory, so it could set out on a run many times larger and fail partway. What
does a gradient run hold, and what dominates it?

**Method.** `memory::Plan::gradient_memory` counts what `gradient::gradient` holds at its
peak, while the forward run is replayed: the forward run, the adjoint's solver (a full copy,
material and model included) and its residuals, a copy of the pressure residuals, the
observed traces, $\lceil N/k \rceil$ checkpoints (the wavefield and the CPML memory), $k + 1$
velocity triples for one segment, the correlation sums (8 doubles per padded node) and the
forward and adjoint strains (12 arrays). `gradient::Run::memory_bytes` now sums the arrays a
real run holds at that moment, and `gradient` frees the replay before it makes the gradient,
so the output never adds to the peak. The test compares the two with and without pressure,
the time-dispersion transform and a free surface (with its sponge), at the default interval
and at one that leaves a short last segment.

**Results.** Exact, byte for byte, in all four. Per padded node the checkpoints and the
segment take $4\,(9 \lceil N/k \rceil + 3(k + 1))$ bytes, about $24\sqrt{3N} \approx
42\sqrt N$ at $k = \lceil\sqrt{3N}\rceil$, against about 108 for the whole forward run.
`examples/layered.toml` with the defaults (1,611 steps, checkpoints every 70): 3.63 GiB against
147 MiB, of which 1.85 GiB checkpoints, 1.33 GiB the segment, 145 MiB the adjoint's solver,
102 MiB the sums and 76 MiB the strains. The same model on $1001 \times 1001 \times 401$
nodes: 795 GiB (the forward run: 32 GiB). With the time error kept at $C = 0.3$ (4,456 steps)
the previous entry's estimate was over 6 GiB, so the new defaults' larger step also cut the
gradient's memory by $\sqrt{N}$.

**Decision.** `gradient` refuses runs that don't fit before allocating anything;
`vibe-rations memory --gradient` itemises them; `gradient.json`'s `memory_bytes` is what the
run held, with the observed traces, and equals the plan. At 25 times the forward run's
memory for 1,611 steps, growing as $\sqrt N$, storing the forward field is what limits gradient
runs on one machine: the case for rebuilding it backwards from boundary values (roadmap step
3), for checkpointing that trades memory for recomputation, or for checkpoints on disk. The
adjoint's solver could also share the forward solver's material and model, 44 bytes per node,
which is small next to them.

**Reproduce:** `just unit counts_what_a_gradient_run_allocates`;
`just memory examples/layered.toml --gradient`.


## 2026-11-20 — L-BFGS inversion

**Question.** Do the gradients drive an inversion that recovers the model, and what does it
need besides the gradient?

**Method** (`src/inversion.rs`). The unknowns are relative changes $x = m / m_0 - 1$ of the
inverted parameters at the free nodes (outside the absorbing layers, below `fixed_above`; $v_s$
stays zero in fluids), so the gradient is $m_0\,\partial\chi/\partial m$. Each source is a shot,
and the balanced misfits and their gradients add up. $\Delta t$ and the layers' damping
(`pml_vp_max`) stay at the starting model's, so the forward map is smooth and the gradient is
its derivative. Each iteration takes the L-BFGS direction [@nocedal1980; @liu1989], the
two-loop recursion with initial matrix $\gamma P$, $\gamma = s^T y / y^T P y$
[@nocedal2006], where $P$ is optionally the source-side pseudo-Hessian, $1 / (I / I_{\max} +
\epsilon)$ with $I = \sum_n |v^{n+\frac12}|^2$ the forward run's energy at the node
[@shin2001]. It scales the direction so that no value changes by more than 2% when there is no
memory and 10% ever, projects onto bounds ($v_p$ below the stability limit of the fixed
$\Delta t$, $v_s \le v_p / \sqrt2$), and backtracks with misfit-only runs until the Armijo
condition holds for the projected step. The pair $(s, y)$ is kept if $s^T y > 0$.

**Experiment.** A homogeneous model ($v_p = 2400$, $v_s = 1300$ m/s, $\rho = 2100$ kg/m³) with
a sphere of radius 45 m, $v_p = 2700$, $v_s = 1500$ m/s, 120 m deep;
40 × 36 × 30 nodes of 10 m, a free surface, 8-node layers; three shots of forces at 30 m depth
(12 Hz Ricker), 31 receivers on the surface recording $v_x$, $v_y$ and $v_z$ for 0.4 s;
inverted for $v_p$ and $v_s$ from the homogeneous model. Errors are the L2 model error over
the sphere's nodes, relative to the anomaly:

| Preconditioner | Fixed | Iterations | Misfit left | $v_s$ error | $v_p$ error |
|---|---|---|---|---|---|
| none | nothing | 4 | 54.8% | 99.1% | 100.0% |
| none | top 60 m | 6 | 13.1% | 84.6% | 100.1% |
| illumination, $\epsilon = 10^{-2}$ | nothing | 6 | 23.8% | 92.5% | 100.1% |
| illumination, $\epsilon = 10^{-3}$ | nothing | 6 | 13.5% | 87.9% | 100.2% |
| illumination, $\epsilon = 10^{-2}$ | top 60 m | 6 | 6.8% | 77.8% | 100.0% |
| illumination, $\epsilon = 10^{-3}$ | top 60 m | 6 | 6.6% | 77.7% | 100.1% |

Without help the gradient is dominated by the sources' and receivers' surroundings, where it is
largest, and L-BFGS spends its steps there. The illumination evens out the source side; the
receivers at the surface still pull, and fixing the top 60 m, which holds both, does most.
With the top fixed, $\epsilon$ hardly matters; without it, $10^{-3}$ is better. Every
iteration here took the full step at the first try (in the smaller test below, one of five
backtracked once), so an iteration costs about one gradient (five forward runs) and one
forward run per shot. $v_p$ didn't move: at 12 Hz its
wavelength (200 m) is twice the sphere's diameter, and the forces radiate mostly S waves
(108 m), which the data are full of.

**Decision.** Precondition by default with $\epsilon = 10^{-3}$; fix the region around the
sources and receivers when they sit near the targets' depth. To come: receiver-side
illumination, frequency continuation [@fichtner2013] to approach the larger anomalies, and
scaling between parameters when $\rho$ is inverted too.

**Review.** An adversarial review found the inversion's safeguards incomplete: with $v_p$
inverted alone, $v_p$ could fall until $\lambda < 0$ and then the model failed validation and
aborted the run; with `parameters = ["vs", "vp"]` $v_s$ was capped by the unprojected $v_p$; a
trial that couldn't be set up ended the line search; at a bound the projected search could
stop while the gradient along the bound's face still pointed downhill; and a nearly silent
component could take over the balanced misfit. Now $v_p$ is projected first and held at or
above $\sqrt2\, v_s$ where $v_s$ isn't inverted; failed trials shorten the step; unknowns
pinned at a bound with the gradient pushing out are left out of the direction (projected
gradient), with steepest descent as a fallback; and a velocity component's weight is floored
at $10^{-4}$ of the loudest one's energy. The inversion's own gradient, with respect to its
unknowns ($v_s$, $\rho$, $v_p$, two shots, velocity and pressure), agrees with extrapolated
central differences down the gradient to $1.1 \times 10^{-5}$
(`the_inversion_gradient_matches_finite_differences`); along a random direction the predicted
change cancelled to $4 \times 10^{-4}$ of that, and round-off held the check at $10^{-2}$. The
other tests' numbers didn't change.

**Reproduce:** `an_inversion_finds_a_sphere` (a smaller version: two shots, 36 × 32 × 26
nodes, 0.3 s, the top 60 m fixed, preconditioned; 3 iterations leave 17.9% of the misfit and a
$v_s$ error of 91.8%, 5 iterations 6.6% and 82.7%). The table came from that test's earlier,
larger setup, with the settings varied.

## 2026-11-20 — The inversion with the new defaults

**Question.** The L-BFGS inversion (previous entry) was built with Taylor coefficients, the
time error kept and cubic receivers. Does it still hold with the defaults this branch
adopted, and what memory does it need?

**Method.** Merged it and reran its tests; varied the scheme, the receivers' positions and
the finite-difference step in its gradient check
(`the_inversion_gradient_matches_finite_differences`: two shots, $v_s$, $\rho$ and $v_p$,
velocity and pressure, extrapolated central differences down the gradient).

**Changes.** Optimised coefficients follow the model's slowest wave, so every trial model
had its own operator; `Inversion::new` now pins `optimised_for` at the start's points per
wavelength, beside $\Delta t$ and `pml_vp_max`. The bound on $v_p$ came from Taylor's
stability limit; it now comes from the stencil the runs use.

**Results.** The check failed at $3.1 \times 10^{-5}$ against its $3 \times 10^{-5}$. The
cause was the geometry, not the defaults: with eight-point interpolation the surface line's
end receivers (x = 70 and 220 m: nodes 7 and 22, whose eight-point reach, nodes 4–11 and
19–26, enters the layers at 0–5 and 24–29) read damped values, which breaks the adjoint's exactness (2026-11-20, "The adjoint and gradients with the
new defaults"); Taylor coefficients with the time error kept gave $7.4 \times 10^{-5}$ there.
With the line at 100–190 m, clear of the layers:

| Scheme | $h$ | Extrapolated error |
|---|---|---|
| optimised, time error kept | $4 \times 10^{-3}$ | $1.6 \times 10^{-7}$ |
| Taylor, time error kept | $4 \times 10^{-3}$ | $1.9 \times 10^{-5}$ |
| Taylor, transform | $4 \times 10^{-3}$ | $2.3 \times 10^{-5}$ |
| defaults | $2 \times 10^{-3}$ | $2.7 \times 10^{-5}$ |
| defaults | $4 \times 10^{-3}$ | $5.1 \times 10^{-5}$ |
| defaults | $6 \times 10^{-3}$ | $1.5 \times 10^{-5}$ |
| defaults | $8 \times 10^{-3}$ | $1.4 \times 10^{-5}$ |
| defaults | $10^{-2}$ | $4.0 \times 10^{-6}$ |
| defaults | $1.2 \times 10^{-2}$ | $1.3 \times 10^{-7}$ |
| defaults | $1.6 \times 10^{-2}$ | $2.5 \times 10^{-5}$ |

The plain differences fall as $h^2$ throughout (2.4% at $10^{-2}$, 0.10% at
$2 \times 10^{-3}$), but the extrapolated ones scatter below $h \approx 10^{-2}$ instead of
shrinking: round-off in the misfit of single-precision traces, which takes over as the
difference shrinks; above it, the extrapolation's $h^4$ error grows. Receivers at 100 m depth
in a larger grid gave $2.0 \times 10^{-5}$ (defaults) and $1.7 \times 10^{-5}$ (Taylor, kept)
at $4 \times 10^{-3}$, the same scatter. The sphere inversion (`an_inversion_finds_a_sphere`)
is unchanged: 17.9% of the misfit and 91.9% of the $v_s$ anomaly left after 3 iterations
(91.8% before), every step taken in one trial.

**Memory.** `memory --invert` counts an inversion exactly: one shot's gradient run, every
shot's observed traces, three models (as it stands, the start, the one stepped to), the
gradient and illumination summed over the shots, and per unknown $8(2m + 5)$ bytes for L-BFGS
memory $m$; `counts_what_an_inversion_allocates` matches a real inversion byte for byte.
`Inversion::new` held its set-up run, a whole solver, through the first gradient; it now
drops it, and `iterate` no longer copies the unknowns and gradient for the line search. The
gradient's illumination adds 8 bytes per interior node: `examples/layered.toml`'s gradient
run needs 3.64 GiB (3.63 before).

**Decision.** The check runs at $h = 10^{-2}$ and refuses receivers next to the layers; its
tolerance stays. The inversion pins the operator. When a check like this is a few
$10^{-5}$ off at one step, scan $h$ before suspecting the gradient.

**Reproduce:** `just physics inversion`; `just unit counts_what_an_inversion_allocates`.

## 2026-11-20 — Rebuilding the forward wavefield backwards

**Question.** A gradient run replays the forward wavefield from checkpoints and keeps a
segment's velocities, about $42\sqrt N$ bytes per padded node: 3.64 GiB for
`examples/layered.toml`, 25 times its forward run. The interior scheme is reversible, so the
field could instead be rebuilt backwards from the final state and values saved around the
absorbing layers [@dussaud2008; @aaker2020; @nguyen2015 compare such schemes in 2D]. How much
does that save, where does it lose, and how far does single precision let it drift? The
alternative it competes with is checkpointing [@griewank2000; @symes2007].

**Step 1: a step back** (`Solver::step_back_with`, `Band`). A forward step is: velocity
update, forces, velocity mirror, stress update (plane-stress moduli and $\sigma_{zz} = 0$ on
the free surface), moments, sponge, stress mirror. The step back undoes these in reverse
order: moments, the stress update, then the band's stresses and the stress mirror, forces,
the velocity update, then the band's velocities and the velocity mirror. Each increment is
computed from the same values as forward and subtracted: the kernels take a sign of $\pm 1$,
which leaves the forward step bit for bit as it was, and a source withdraws exactly what it
added. The CPML and the sponge act only in the layers, which the step back doesn't rebuild,
and $\sigma_{zz}$ on the surface was zero before the step as after it. So in exact
arithmetic the region outside the layers, $I$, comes back exactly, given what the stencils
read from outside it: values within $L$ nodes of $I$ along an axis ($L$ the stencil's
half-length). The band keeps the velocities on that whole shell, edges included, and each
stress only on the faces across which the velocity update differentiates it (6 values per face
node). The velocities on the edges are there for the gradient: the strain rates at positions
just outside $I$ that feed its first nodes (the shear moduli's harmonic means, the density's
arithmetic means) read velocities along the faces. Above a free surface the mirrors rebuild
everything. Records are taken before each forward step, so the step back from $n + 1$ to $n$
reads the record of state $n$. Stepping back 80 steps from the end of a run with a force and an
explosion on a $30^3$ grid, 5-node layers, retraced $I$ to $1.5 \times 10^{-6}$ of each array's
peak, with a free surface and with layers all round alike
(`simulation::tests::steps_back_inside_the_band`).

**Step 2: in the gradient** (`gradient_with`, `Strategy::Reconstruct`). The forward field is
needed in reverse order: the stiffness term pairs $\tilde\varepsilon^{n+1}$ with the strain
rate of $v^{n+\frac12}$, the density term uses $v^{n+\frac12} - v^{n-\frac12}$. So each
backward step copies $v^{n+\frac12}$, steps back, and correlates with the copy and the rebuilt
$v^{n-\frac12}$. Saving the band for the whole run is one way; the other, which the memory
below argues for, saves it for segments of $k$ steps, replaying each segment but the last
from a checkpoint at its start (the last is saved on the way forward) and rebuilding it from
its end, which the replay reaches bit for bit. The error then accumulates over a segment, not
the run, at the cost of one more pass of the solver for all but the last segment. On the
small run of the gradient's unit tests (21 steps, two layers, a force; free surface; 4-node
layers) the rebuilt gradient at every node of $I$ matches the replay's to
$7.4 \times 10^{-8}$ (segments of 1 step), $3.5 \times 10^{-7}$ (7), $5.7 \times 10^{-7}$ (the
default) and $4.0 \times 10^{-6}$ (the whole run) of its largest value
(`gradient::tests::rebuilt_gradients_match_the_replay`). Inside the layers the rebuilt field,
and the gradient, mean nothing; the inversion only updates nodes in $I$.

**Step 3: memory.** A band record holds $3\,|\text{shell}| + 3\,\Sigma\,\text{faces}$ values,
about $6L$ per node of $I$'s surface; a checkpoint 9 arrays and the CPML memory. With
segments of $k$ steps the reconstruction holds $\lceil N/k\rceil - 1$ checkpoints and $k$
records, least at $k \approx \sqrt{N C / B}$ (`reconstruction_segment`); the plan counts it
exactly (`counts_what_a_rebuilding_gradient_run_allocates`). The gradient's peak:

| Grid | Checkpoints | Rebuilt, segments | Rebuilt, whole run |
|---|---|---|---|
| `examples/layered.toml`, $129 \times 129 \times 81$, 1,611 steps | 3.64 GiB | 1.68 GiB ($k = 202$) | 5.67 GiB |
| the same on $1001 \times 1001 \times 401$ | 798 GiB | 245 GiB ($k = 323$) | 466 GiB |

A record of `layered.toml` is 862,968 values (3.3 MiB), against 60 MiB for a checkpoint and
19 MiB for a step of the replayed segment. Saving the band for the whole run loses on the
small grid, where its surface is large next to its volume ($B N$ grows as $N$, the
checkpoints as $\sqrt N$), and wins on the large one; segments win on both, by 54% and 69%,
for one more pass.

**Decision so far.** Offer it as `gradient --reconstruct [--segment N]` beside the default,
checkpoints, which stay the default (also in the inversion) until the drift is measured.

**Step 4: checks** (`tests/physics.rs`). The rebuilt field against the run it retraces, its
largest difference outside the layers over the run relative to each array's peak: order 4
(251 steps) $7.5 \times 10^{-7}$ along a free surface and $6.3 \times 10^{-7}$ with layers all
round; order 8 (283 steps) $6.2 \times 10^{-7}$ and $1.2 \times 10^{-6}$; water under the
surface with rigid walls (213 steps) $9.6 \times 10^{-7}$
(`the_rebuilt_wavefield_follows_the_run`, tolerance $5 \times 10^{-6}$). The rebuilt gradient
against the replay's on the same models: $2.9$–$7.1 \times 10^{-7}$ of each parameter's
largest value, default segments or the whole run (`rebuilt_gradients_match_the_replay`,
$3 \times 10^{-6}$). The finite-difference checks on the reconstruction path give the replay's
numbers within noise (rebuilt, then replayed): order 4 $v_p$ $2.6 \times 10^{-4}$ /
$2.8 \times 10^{-4}$, $v_s$ $2.1 \times 10^{-5}$ / same, $\rho$ $4.4 \times 10^{-5}$ / same;
order 8 $v_p$ $1.4 \times 10^{-6}$ / $3.9 \times 10^{-6}$, $v_s$ $1.0 \times 10^{-5}$, $\rho$
$1.6 \times 10^{-5}$; walls and water $v_p$ $6.3 / 6.4 \times 10^{-5}$, $v_s$
$1.2 \times 10^{-5}$, $\rho$ $1.6 \times 10^{-4}$
(`the_gradient_matches_finite_differences_when_rebuilt`). The other baselines are unchanged:
the forward step is bit for bit what it was.

**Step 5: drift** (`just drift`, `studies/reconstruction.rs`). A $48 \times 40 \times 36$ model
(10 m; two layers, a sphere, a force and an explosion at 14 Hz; 8-node layers;
`optimised_for = 4`), the drift relative to each array's peak over the run after stepping
back the given number of steps from the end. By run length (order 8, $C = 0.85$, free
surface, 3.6 s, 2,905 steps):

| Steps back | 1 | 10 | 100 | 1000 | 2000 | 2905 (to the start) |
|---|---|---|---|---|---|---|
| Drift | $3.3 \times 10^{-12}$ | $4.5 \times 10^{-12}$ | $1.3 \times 10^{-11}$ | $3.5 \times 10^{-11}$ | $9.8 \times 10^{-11}$ | $3.3 \times 10^{-7}$ |

It grows where the field is loud, not with the number of steps. By forward step, with the
field's own largest value on the same scale:

| Step | 1000 | 500 | 300 | 200 | 100 | 50 | 0 |
|---|---|---|---|---|---|---|---|
| Drift | $6.8 \times 10^{-11}$ | $8.4 \times 10^{-10}$ | $5.8 \times 10^{-8}$ | $1.3 \times 10^{-7}$ | $4.8 \times 10^{-7}$ | $3.7 \times 10^{-7}$ | $3.3 \times 10^{-7}$ |
| Field | $3.5 \times 10^{-5}$ | $2.4 \times 10^{-3}$ | $6.7 \times 10^{-2}$ | $0.15$ | $0.81$ | $0.29$ | 0 |

One step back from the exact final state: $6.4 \times 10^{-13}$. The drift rises from
$6 \times 10^{-8}$ to $5 \times 10^{-7}$ while the rebuilt field passes through its loudest
200 steps, about ten units of single-precision round-off ($6 \times 10^{-8}$) at that
amplitude, and stays as an absolute error once the field is quiet again. By stencil order and
Courant fraction, 1.2 s, all the way back: order 4 $7.0 \times 10^{-7}$ (860 steps), 8
$6.2 \times 10^{-7}$ (969), 12 $8.1 \times 10^{-7}$ (1,006), 16 $6.7 \times 10^{-7}$ (1,027);
order 8 at $C = 0.5$ $1.1 \times 10^{-6}$ (1,646 steps) and at $C = 0.3$ $7.6 \times 10^{-7}$
(2,743). Neither matters beyond a factor of two; three times the steps through the same loud
phase add little. By boundary, order 8, 969 steps (100 and 300 steps back, then all the way):

| Boundary | 100 | 300 | All the way |
|---|---|---|---|
| Layers, free surface | $4.2 \times 10^{-11}$ | $1.6 \times 10^{-10}$ | $6.2 \times 10^{-7}$ |
| Layers all round | $9.8 \times 10^{-12}$ | $2.1 \times 10^{-11}$ | $4.7 \times 10^{-7}$ |
| Rigid walls, no layers | $4.6 \times 10^{-8}$ | $7.4 \times 10^{-8}$ | $6.7 \times 10^{-7}$ |
| Rigid walls, free surface | $5.3 \times 10^{-8}$ | $9.4 \times 10^{-8}$ | $8.0 \times 10^{-7}$ |
| Layers, 60 m of water at the surface | $2.7 \times 10^{-9}$ | $9.0 \times 10^{-9}$ | $3.5 \times 10^{-6}$ |

With rigid walls the band is the halo, always zero, and no layers or sponge are involved, so
their drift is the scheme's round-off alone: it is the same at the start as with layers and a
free surface. It is larger at 100–300 steps back only because the walls keep the field loud
throughout. So the layers and the free surface add nothing measurable: in exact arithmetic
the band makes the rebuilt field exact, and the whole drift is single precision. Water is the
exception at five times the rest, $3.5 \times 10^{-6}$, which we haven't traced; in a fluid
the stresses are pressure alone and the velocities large, which changes how round-off in each
array weighs.

**Step 6: in the gradient, and cost.** The rebuilt gradient against the replay's, outside the
layers, on the same model (969 and 2,905 steps), with memory and time on the container's 4
cores:

| | 969 steps | | | 2,905 steps | | |
|---|---|---|---|---|---|---|
| | off by | memory | time | off by | memory | time |
| Checkpoints | | 208 MiB | 4.3 s | | 335 MiB | 9.6 s |
| Segments of 10 | $1.7 \times 10^{-7}$ | 574 MiB | 5.0 s | $8.1 \times 10^{-8}$ | 1.62 GiB | 12.7 s |
| Segments of 100 | $1.8 \times 10^{-7}$ | 125 MiB | 4.9 s | $1.7 \times 10^{-7}$ | 237 MiB | 12.0 s |
| Default (108; 194) | $2.4 \times 10^{-7}$ | 123 MiB | 4.8 s | $2.4 \times 10^{-7}$ | 191 MiB | 12.1 s |
| Whole run | $1.4 \times 10^{-6}$ | 424 MiB | 4.0 s | $1.3 \times 10^{-6}$ | 1.17 GiB | 10.2 s |

(Times from a second run of the study; the first gave 3.5 s for checkpoints, 4.0 s for the
default segments and 3.3 s for the whole run at 969 steps, and 10.2, 12.2 and 10.3 s at 2,905:
on a grid this small they vary by about 20%.) Segments reset the drift at each checkpoint, so the gradient's error is set by one
segment's loudest stretch: $2 \times 10^{-7}$ with the default against $1.4 \times 10^{-6}$ for
the whole run. On `examples/layered.toml` ($129 \times 129 \times 81$, 1,611 steps, a gradient
for the upper crust's $v_s$ lowered from 2600 to 2500 m/s; `gradient --reconstruct`):

| Strategy | Memory | Time | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|
| Checkpoints, every 70 | 3.64 GiB | 70.2 s | | | |
| Rebuilt, segments of 202 | 1.68 GiB | 80.2 s | $2.6 \times 10^{-6}$ | $4.9 \times 10^{-7}$ | $5.7 \times 10^{-7}$ |
| Rebuilt, the whole run | 5.67 GiB | 72.3 s | $3.9 \times 10^{-6}$ | $8.9 \times 10^{-7}$ | $6.9 \times 10^{-7}$ |

The last three columns are the largest difference from the replay's gradient outside the
layers, relative to its largest value (from the written single-precision arrays). The
misfits agree to every printed digit. Segments cost 14% more time here (one more pass over
all but the last segment), the whole run 3% (a step back is a little cheaper than a step:
no CPML), and on the small grid above 12–26% and -7 to +6%.

**Decision.** Keep checkpoints the default everywhere, the inversion included; the
reconstruction is an option (`gradient --reconstruct`), not bit-exact. Its error is
single-precision round-off, $10^{-7}$–$10^{-6}$ of the gradient's largest value, set by how
loud the field gets within a segment, not by run length, order, time step, layers or free
surface; for an inversion that is far below the finite differences' own resolution and
the forward modelling's error. Use segments (the default) to halve the gradient's memory on
grids like `examples/layered.toml`, and to cut it by two thirds on large ones, at about 15%
more time; save the band for the whole run only on large grids, where it needs less memory
than checkpoints and no extra pass. Switching the default is a separate decision, once the
inversion has been run both ways.

**Reproduce:** `just physics rebuilt` (the checks); `just drift` (steps 5 and 6); `just memory
examples/layered.toml --gradient [--reconstruct [--segment 100000]]` (step 3); for the last
table, `just run examples/layered.toml --out out/rebuild/observed`, then `just gradient
guess.toml out/rebuild/observed [--reconstruct [--segment 100000]]` with `guess.toml` the
example with the upper crust's `vs = 2500.0`, and compare the `grad_*.npy`.

## 2026-11-20 — Misfits beyond L2: filtered traces, time shifts and phases

**Question.** Roadmap step 5: the L2 waveform misfit is the only one, and it cycle-skips once
the starting model is half a period off [@bunks1995]. Which misfits to add, and how to keep
the gradient that of the discrete run, checked by finite differences, as the adjoint and the
gradient are? Each misfit must be a function of the sampled traces with its *exact* derivative
as the adjoint source (`gradient::gradient` takes $(\chi, \partial\chi/\partial s)$).

**Method** (`src/misfit.rs`). Three pieces, each derived for the samples, not for continuous
signals, with a literature and numerical check by research agents (Crossref for every
reference; the papers' equations read where open access).

*Low-pass filter.* A digital Butterworth filter [@butterworth1930] of order $n$: the analog
prototype's poles, prewarped, through the bilinear transform, as second-order sections,
$|H(f)|^2 = 1 / (1 + (\tan \pi f \Delta / \tan \pi f_c \Delta)^{2n})$. Applied forwards and then
backwards, starting at rest, with no padding. A causal recursion started at rest is, on $N$
samples, the lower-triangular Toeplitz matrix $H$ of its impulse response; reversing time
($R$) gives $R H R = H^T$, so the forward–backward filter $F = R H R H = H^T H$ is symmetric
and positive semi-definite. Hence the adjoint source of $\chi(F s, F d)$ is
$F\, \partial\chi/\partial(F s)$: the same filter, no separate transpose. Libraries that pad
the ends or start from steady state (e.g. SciPy's `filtfilt`) are not symmetric. The corner
$f_c$ is where the zero-phase filter halves the amplitude.

*Cross-correlation time shift* [@luo1991]. Per trace, $C(k) = \sum_n s[n + k]\, d[n]$ for
$|k| \le K$ (`max_shift`), $k^*$ its largest, and a parabola through
$a, b, c = C(k^* - 1), C(k^*), C(k^* + 1)$:
$$T = (k^* + \delta)\,\Delta, \qquad \delta = \frac{a - c}{2D}, \quad D = a - 2b + c, \qquad \chi = \tfrac12 \sum T^2 .$$
$T > 0$ when the synthetic is late: the sign of [@tromp2005]'s "predicted minus observed",
opposite to [@luo1991]'s $\Delta\tau$ and [@dahlen2000]'s $\delta T$. With
$\partial C(j)/\partial s[m] = d[m - j]$,
$$\frac{\partial T}{\partial s[m]} = \frac{\Delta}{D}\Big[(\tfrac12 - \delta)\, d[m - k^* + 1] + 2\delta\, d[m - k^*] - (\tfrac12 + \delta)\, d[m - k^* - 1]\Big],$$
the observed trace's slope at the shift found, divided by the correlation's curvature: the
discrete form of [@luo1991]'s eq. 7b. For $|k^*| < K$, $b \ge a, c$ gives $D \le 0$ and
$|\delta| \le \frac12$, and where $k^*$ jumps to the next lag both parabolas give the same half
sample: $T$ is continuous, its derivative jumps. At $|k^*| = K$, $\delta$ is held within
$\pm\frac12$ (no derivative while held), so $T$ saturates at $\pm(K + \frac12)\Delta$ instead of
extrapolating; a synthetic that correlates positively nowhere (a silent one) gets that
saturated value, so a model cannot lower the misfit by silencing a trace. Traces quieter than
$10^{-4}$ of the loudest of their kind (velocity, pressure), judged on the observed data only,
are left out, so the selection does not depend on the model.

*Time–frequency phase* [@fichtner2008]. A Gabor transform with a unit-norm Gaussian window of
width $\sigma = 1/f_0$ ("the dominant period", their §2.2.3), truncated at $\pm 3\sigma$, windows
every $\sigma/2$, frequencies every $1/(4\pi\sigma)$ from the first above zero to $1.2 f_{hi}$
(the Nyquist cell, being real, is left out); $f_0$ is the stage's corner frequency or the
sources' dominant frequency, $f_{hi}$ the corner or $2.5 f_0$. They define
$\chi = \int W^2 \Delta\varphi^2$ with $\Delta\varphi = \arg(\tilde u\, \tilde u_0^*)$ and
$W = |\tilde u_0|$ or $\log(1 + |\tilde u_0|)$ normalised. Taken literally on samples it has two
non-differentiable features: a branch cut at $\Delta\varphi = \pm\pi$, and $1/|\tilde u|$ where
the synthetic lacks an arrival that the data have (any scatterer missing from the starting
model), which in a prototype made the gradient about $10^7$ times larger there and the
finite-difference check fail at every step. We compare instead
$$\chi = \tfrac12 \sum_{\text{cells}} W^2 |u - u_0|^2, \qquad u = \frac{z}{\sqrt{|z|^2 + \epsilon^2}},$$
$z$ the synthetic's coefficient, $u_0$ likewise the observed one's, $\epsilon = 0.05 \max|z_0|$
per trace. Where both are large, $|u - u_0|^2 = 2 - 2\cos\Delta\varphi \approx \Delta\varphi^2$; it
is smooth everywhere and bounded where $|z| \to 0$. $W = \text{taper}(f)\, |z_0| / \max|z_0|$
where that ratio is at least 0.05, else 0 (Kristeková et al. weight by the reference's
$|W_r|$ too [@kristekova2009]), from the observed trace alone, normalised to $\sum W^2 = 1$ per component, like the L2 misfit's
balancing. With $q = |z|^2 + \epsilon^2$ and $e = u - u_0$,
$d\chi = \mathrm{Re}(A\, dz)$, $A = W^2 q^{-1/2} (\bar e - \mathrm{Re}(\bar e z)\, \bar z / q)$, and
$dz = G\, ds$ with $G$ the transform's kernel, so the adjoint source is $\mathrm{Re}(G^T A)$.
LASIF's implementation [@krischer2015] was read and not followed: its weight depends on the
synthetic, its denominator is a water level and its resampling is not transposed, so its
adjoint source is not the derivative of its misfit.

**Results** (`just unit misfit`).

- Filter: $\langle F x, y\rangle = \langle x, F y\rangle$ to $8.9 \times 10^{-15}$ (relative); the measured gain
  matches the squared Butterworth response to $10^{-3}$ at orders 1–6; a pulse inside the band
  keeps its peak's sample.
- Time shift, f64: central differences agree with the derivative to $10^{-6}$ (relative)
  along four directions, between lag jumps. Parabola bias, Ricker at $P$ samples per peak
  period, true shifts across a sample, at most 0.049 samples at $P = 5$ (1.0% of a period), 0.011
at 10 (0.11%), $2.8 \times 10^{-3}$ at 20 and $4.4 \times 10^{-4}$ at 50 ($9 \times 10^{-6}$ of a
period), falling as $P^{-2}$. The bias is odd and zero at whole and half
  samples, so it does not move the minimum for consistent data. Against the familiar
  adjoint source $T\,\dot s / \int s \ddot s$ [@tromp2005; @dahlen2000], which assumes $d$ is a
  shifted copy of $s$: it agrees to $1.5 \times 10^{-7}$ for a whole-sample shift of a copy and
$9.3 \times 10^{-4}$ for 3.3 samples, but for traces of different shape (two Rickers against
one) the two point 27° apart (cosine 0.89) and differ by 45%. Using it would fail the
finite-difference check.
- Phase: $\mathrm{Re}\langle G x, a\rangle = \langle x, G^T a\rangle$ to $10^{-12}$; finite
  differences to $10^{-6}$ with an arrival in the synthetic that the data lack; identical
  traces give 0, a synthetic three times too loud $1.1 \times 10^{-4}$ (from $\epsilon$, in the
  faint cells) against 0.29 for one shifted by a tenth of a period that has an extra arrival.
  Cells at 12 Hz and 1 ms
  sampling: windows every 42 samples, 250 samples either side, 37 frequencies.
- Through `Misfit` (f32 traces, weights, filter), all three misfits, filtered or not, agree
  with central differences to $2 \times 10^{-3}$ (f32 round-off).

**Decision.** Keep the parabola (closed form, local, exact derivative); its bias is below
$10^{-3}$ of a period at the sampling these runs record. Use the regularised phase misfit,
documented as such, rather than $\Delta\varphi^2$ literally. Weights and selections come from the
observed data only, so each misfit is one smooth (time shift: piecewise smooth) function of
the synthetics.

**Reproduce:** `just unit misfit`; the numbers above,
`cargo test --release --lib misfit_study -- --ignored --nocapture`.

## 2026-11-20 — Choosing the misfit, and frequency continuation

**Question.** Roadmap step 6 asks for frequency continuation: invert the low frequencies
first, whose misfit has wider basins, then add the higher ones [@bunks1995]; frequency-domain
codes choose the frequencies by the survey's geometry [@sirgue2004], and Fichtner et al.
broaden the period band as the iterations go [@fichtner2013, §3.2.4; their "multiscale" is
mainly about spatial scales]. How should stages and the new misfits (previous entry) enter
the inversion without losing the exactness of its gradient?

**Method** (`src/inversion.rs`, `[inversion] misfit`, `[[inversion.stage]]`). A stage
low-pass filters the observed and the synthetic traces alike at its `max_frequency`, the
standard way to apply a multiscale strategy in the time domain [@bunks1995], and runs its
`iterations` with its own misfit, or the inversion's. Bunks et al. filtered the source
wavelet and the data instead [as described by @boonyasiriwat2009], which lets the low stages
run on coarser grids; here the grid and $\Delta t$ are pinned for the gradient's exactness, so
that advantage is gone, and a filtered source can only give a causal filter, not the zero-phase
one. Filtering the traces keeps one simulation per shot for every stage, and the filter is its
own transpose, so the adjoint source needs nothing more. At each stage's start
(`Inversion::begin_stage`): each shot's misfit is rebuilt from the observed traces (shared,
not copied, when unfiltered); the L2 misfit's balancing weights are taken from the *filtered*
observed traces; the phase misfit's scale $f_0$ is the stage's corner (the sources' dominant
frequency without one); L-BFGS forgets its pairs, since $(s, y)$ pairs describe the curvature
of another misfit [@nocedal2006] (Modrak & Tromp found restarting at each transition faster in
all nine of their test cases, and without it four failed [@modrak2016, §8.1]); and the misfit, gradient and preconditioner are evaluated
afresh at the model as it stands. The unknowns stay relative to the starting model, so stages
continue one another's model. Every stage's filter is checked against the traces' Nyquist
frequency before the first one runs. Without stages there is one stage on the traces as
recorded, so the defaults reproduce the previous inversion bit for bit: the unfiltered L2
misfit is still `l2_misfit` with the same weights.

**Gradient checks.** The inversion's gradient against extrapolated central differences
down the gradient (`the_inversion_gradient_matches_finite_differences`' model: two shots,
$v_s$, $\rho$ and $v_p$, velocity and pressure), relative error, at steps $h$ and $h/2$:

| Misfit | $h = 2 \times 10^{-3}$ | $5 \times 10^{-3}$ | $10^{-2}$ | $2 \times 10^{-2}$ |
|---|---|---|---|---|
| L2, filtered at 10 Hz | $1.4 \times 10^{-5}$ | $1.0 \times 10^{-5}$ | $1.5 \times 10^{-5}$ | $1.8 \times 10^{-4}$ |
| time shifts | $4.3 \times 10^{-5}$ | $2.0 \times 10^{-4}$ | $4.4 \times 10^{-4}$ | $5.6 \times 10^{-4}$ |
| time shifts, filtered at 10 Hz | $7.5 \times 10^{-6}$ | $3.1 \times 10^{-6}$ | $2.2 \times 10^{-4}$ | $1.7 \times 10^{-3}$ |
| phase | $3.9 \times 10^{-5}$ | | $4.2 \times 10^{-6}$ | |
| phase, filtered at 10 Hz | $3.4 \times 10^{-5}$ | | $1.0 \times 10^{-5}$ | |

The filtered L2 and phase misfits behave like the plain L2 one (previous entries): round-off
in single-precision traces below $h \approx 10^{-2}$, the extrapolation's $h^4$ above. The time
shifts do not converge cleanly with $h$: their plain differences at $5 \times 10^{-3}$ were
$7.5 \times 10^{-5}$ and, at half the step, $1.7 \times 10^{-4}$, worse. Each trace's shift is
continuous but its derivative jumps where the correlation's peak moves to the next lag
(previous entry), and with 42 traces some cross a jump within a few $10^{-3}$ of relative
model change. The jumps are small (in a prototype the slope changed by 4%, 2% and 1% at 5, 10 and
20 samples per period, less at the 70 these traces have, 100 filtered), so the check holds at
small steps; a wrong derivative would be off by tens of per cent. Low-pass filtering makes the traces smoother and
the check cleaner.

**Memory.** A filtering stage keeps a filtered copy of every shot's observed traces; the plan
(`memory --invert`) counts it when any stage filters, and `counts_what_an_inversion_allocates`
still matches a real inversion byte for byte, with and without a filtering stage.

**Decision.** The test checks filtered L2 and phase at $h = 10^{-2}$ and the filtered time
shifts at $2 \times 10^{-3}$, all within the existing $3 \times 10^{-5}$
(`the_misfits_gradients_match_finite_differences`). `iterations` beside stages is refused
rather than guessed at.

**Reproduce:** `just physics misfits_gradients`; `just unit stages`;
`just unit counts_what_an_inversion_allocates`.

## 2026-11-20 — Filtering up to the record's end

**Question.** A research agent's check of the stages (previous entry) against ObsPy's
filtering [@beyreuther2010] and the literature found the filter right (symmetric to
$10^{-14}$, the same operator as ObsPy's zero-phase `lowpass`) but inexact near the end of a
record: the forward pass rings on for several periods of the corner after the last sample,
and the record cut that ringing off, so even a trace at rest by its end came out distorted.
How much, and does padding keep the filter its own transpose?

**Method.** Append $M$ zeros to each trace, filter forwards and backwards, and keep the first
$N$ samples: $G = P^T F P$ with $P$ the padding, symmetric because $F$ is. The slowest pole of
an order-$n$ Butterworth filter decays as $e^{-2\pi f_c \sin(\pi/2n)\, t}$, so
$M = \lceil 2.4 / (f_c \Delta \sin(\pi / 2n)) \rceil$ samples bring it below $10^{-6}$ (2091 samples
at 3 Hz, 1 ms, order 4). The start needs nothing: the forward pass runs first, from rest, so
a trace at rest at its start is filtered exactly there. A 12 Hz Ricker filtered at 3 Hz was
compared with the same pulse in a record ten times as long.

**Results.** Largest error relative to the filtered pulse's peak:

| Pulse ends before the record does | Without zeros | With them |
|---|---|---|
| about $0.5 / f_c$ | 0.56 | $8.1 \times 10^{-14}$ |
| about $3 / f_c$ | $1.4 \times 10^{-3}$ | $3.0 \times 10^{-14}$ |

The padded filter stays symmetric to $10^{-12}$ (unit test). Through the inversion's
finite-difference check (previous entry's model, whose 0.25 s records at a 10 Hz corner are
2.5 periods of the corner long, so their ends mattered), the filtered L2 misfit's gradient now
agrees to $4.4 \times 10^{-7}$ at $h = 10^{-2}$ ($1.5 \times 10^{-5}$ before). The filtered time
shifts changed with the traces, and at $h = 2 \times 10^{-3}$, which had happened to miss every
lag jump before, the coarse difference now crossed one ($8.5 \times 10^{-4}$). Scanning $h$:
$2.2, 1.4, 1.3 \times 10^{-4}$ at $h = 2.5 \times 10^{-4}, 5 \times 10^{-4}, 10^{-3}$, no trend,
which is round-off in the shifts of single-precision traces; $8.5 \times 10^{-4}$ and
$2.0 \times 10^{-3}$ at $2 \times 10^{-3}$ and $3 \times 10^{-3}$, the jumps.

**Decision.** Pad. The time shifts' check runs at $h = 10^{-3}$ against $5 \times 10^{-4}$: their
derivative is exact between lag jumps, a wrong one would be off by tens of per cent, and a
smooth sub-sample estimate (Newton on the correlation's band-limited interpolant, which a
research prototype found unbiased and free of jumps) would cost all $2N - 1$ lags of every
trace without an FFT; it stays an option if the jumps hamper L-BFGS. Records shorter than a
few periods of a stage's corner are still edge-dominated: a cut arrival can't be filtered
correctly by any filter.

**Reproduce:** `just physics misfits_gradients`; the table,
`cargo test --release --lib misfit_study -- --ignored --nocapture`.

## 2026-11-21 — The misfits and stages on two test inversions

**Question.** Do the new misfits and frequency-continuation stages (previous entries) help
the inversion, and where? Frequency continuation and traveltime-like misfits exist to widen
the basin of attraction when the starting model is more than half a period off
[@bunks1995; @luo1991; @fichtner2008]; with a start inside the basin, L2 should do at least as
well.

**Method** (`studies/inversion_study.rs`, `just study`). Two surveys, each inverted from the
same start by every variant; after each stage, the balanced L2 misfit of the model (one scale
for every variant, relative to the start's) and the model error over a target, relative to
the start's error.

- *Sphere*: `an_inversion_finds_a_sphere`'s survey (two force shots at 12 Hz, 50 surface
  receivers, the top 60 m fixed), $v_p$ and $v_s$ from the homogeneous start, 6 iterations;
  the target is the sphere.
- *Slow start*: a homogeneous model ($v_p = 2400$, $v_s = 1300$ m/s), started 20% too slow
  in both, 60 × 36 × 28 nodes of 10 m, two force shots at 30 m depth and 400 m apart, 43
  receivers on a 420 m surface line, 0.5 s, nothing fixed, 8 iterations. At the far offsets
  (about 410 m) the start's P waves come about half a period (43 ms at 12 Hz) late and its S
  waves about a full period (79 ms); the S waves are half a period late at about 220 m. The
  target is every free node below 60 m.

**Results.**

| Sphere, 6 iterations | L2 left | $v_s$ error | $v_p$ error |
|---|---|---|---|
| L2 | 5.4% | 81.1% | 100.9% |
| L2 below 6 Hz (3), then all (3) | 36.1% → 7.1% | 82.8% → 78.9% | 98.9% |
| time shifts (3), then L2 (3) | 61.1% → 9.7% | 95.9% → 86.5% | 100.6% |
| phase (6) | 12.4% | 86.8% | 101.5% |
| phase (3), then L2 (3) | 32.5% → 7.9% | 94.8% → 84.4% | 100.9% |

| Slow start, 8 iterations | L2 left | $v_s$ error below 60 m | $v_p$ error |
|---|---|---|---|
| L2 | 10.5% | 101.7% | 100.3% |
| L2 below 4 Hz (3), 8 Hz (3), then all (2) | 86.3% → 55.4% → 35.1% | 100.0% | 100.2% |
| time shifts (4), then L2 (4) | 67.0% → 16.6% | 99.3% | 99.9% |
| phase (4), then L2 (4) | 88.4% → 29.2% | 100.7% | 100.1% |

Each variant took 70–80 s (sphere) or 170–290 s (slow start) on 4 cores shared with other
work.

On the sphere, whose start is well inside L2's basin, L2 fits the data best; going through
6 Hz first ends with the smallest $v_s$ error (78.9% against 81.1%) at a little more misfit.
The time shifts and phases ignore amplitudes, so they fit less of the L2 misfit, and three
L2 iterations afterwards don't make up for it. On the slow start the test does not
discriminate: no variant changed the deep model in 8 iterations (errors 99–102%), while L2
lowered its misfit to 10.5%: the updates went where the preconditioned gradient is largest,
around the sources and receivers, which nothing held fixed here. The low-passed stages kept
little of the data's energy (a 12 Hz Ricker keeps about 0.5% of its energy below 4 Hz, as a
research agent measured for the filter) and moved slowly.

**Decision.** Keep L2 on the traces as recorded as the default; the misfits and stages are
options, with exact gradients, for starts outside L2's basin. Testing that they widen the
basin needs a survey with more propagation (several wavelengths to the targets) and more
iterations than this machine affords for a test, and a reference for what reaches the deep
model (fixing the near-surface, or the receivers' side of the illumination; next entries).

**Reproduce:** `just study misfits_on_a_sphere`; `just study slow_start` (about 6 and 15
minutes).

## 2026-11-21 — Scaling each parameter's steps

**Question.** Roadmap step 6 asks for parameter scaling for $\rho$. In multiparameter FWI the
classes' gradients differ in size and in how well the data constrain them, and an inversion
"is very sensitive to the parameter scaling" even with an approximate Hessian
[@lavoue2014]; density is the least resolved of the elastic parameters [@kohn2012;
@operto2013]. What should the scaling be here, where the unknowns are already relative
changes $x = m/m_0 - 1$?

**Literature** (read by a research agent on the publishers' pages; equations as images
were not read). Prieux et al. normalise each class by its mean in the starting model, so that
the classes share an order of magnitude, and start L-BFGS from a Gauss–Newton diagonal
[@prieux2013]; that is what relative unknowns already do. Kamei & Pratt scale the second
class's gradient by a factor $\xi$ chosen from trade-off curves (0.025–0.075 for
attenuation), although the gradients were "similar in magnitudes" [@kamei2013]. Köhn et al.
"normalize the material parameters and the gradients" without saying how in the readable
text [@kohn2012].

**Method** (`[inversion.scale]`, `Inversion::preconditioner_for`). A factor $w_c$ per
parameter multiplies the preconditioner: $P' = D^2 P$, $D = \mathrm{diag}(\sqrt{w_c})$. L-BFGS
with initial matrix $\gamma P'$ and pairs $(s, y)$ gives exactly $D$ times the direction of
L-BFGS on $z = D^{-1} x$ with pairs $(D^{-1}s, D y)$, gradient $D g$ and $\gamma P$
[@nocedal2006]: $s^T y$ and $\gamma$ are unchanged, and so are the Armijo test (which uses
$g^T s$) and the bounds, which act on $x$. So a factor is a change of variables for its
class, and the pairs stay valid if the factors change (L-BFGS converges for any bounded,
positive-definite initial matrix [@liu1989]). Without the illumination, the factors alone
make the preconditioner. The first step's largest change in class $c$ becomes
`initial_step` times $w_c \max_c |P g| / \max_{c'} (w_{c'} \max_{c'} |P g|)$. A unit test
checks the change of variables to $10^{-14}$; factors of 1 leave every result bit for bit.

**Experiment.** The sphere survey inverted for $v_s$, $\rho$ and $v_p$, the top 60 m fixed,
5 iterations, with $\rho$'s factor 1, 0.3 and 0.1: once with a denser core too ($\rho$ 2300
against 2100 kg/m³), and once with none, where any change of $\rho$ is cross-talk. Errors
over the sphere, relative to the start's; for the second, the rms relative change of $\rho$
there:

| $\rho$'s factor | L2 left | $v_s$ error | $v_p$ error | $\rho$ error (denser core) |
|---|---|---|---|---|
| 1 | 6.6% | 85.0% | 100.4% | 79.6% |
| 0.3 | 6.1% | 84.1% | 100.0% | 92.3% |
| 0.1 | 6.6% | 83.2% | 99.8% | 97.1% |

| $\rho$'s factor | L2 left | $v_s$ error | $v_p$ error | $\rho$ changed (no anomaly) |
|---|---|---|---|---|
| 1 | 6.2% | 86.0% | 101.1% | 1.78% |
| 0.3 | 7.4% | 82.5% | 101.1% | 0.74% |
| 0.1 | 6.3% | 83.4% | 101.0% | 0.26% |

Where density has no anomaly, a smaller factor cuts its cross-talk sevenfold and the $v_s$
anomaly is recovered a little better; where it has one, the same factor leaves it mostly
unrecovered (97% at 0.1). The factor is a trade-off between the two, as Kamei & Pratt found
for attenuation [@kamei2013], and nothing in the data alone says which case holds.

A research agent also measured, in a copy of this code, that the relative unknowns already
balance the classes: at the start, the largest preconditioned gradient of $\rho$ was 0.70–0.78
of $v_s$'s, and $v_p$'s 1/37 of it (its wavelength is twice the sphere's). Equalising the
classes' largest (or rms) preconditioned gradients automatically made it worse: $v_p$, barely
constrained, was amplified 37-fold into cross-talk ($v_p$ error 109–115%, misfit no better).

**Decision.** Fixed factors, 1 by default, set per inversion (`[inversion.scale] rho = 0.3`,
say) where density takes up what the velocities should explain; no automatic equalisation.
Choosing them is the trade-off-curve exercise of Kamei & Pratt.

**Reproduce:** `just study density_scaling` (about 5 minutes); the unit tests
`preconditioner_factors_change_variables` and `scale_multiplies_each_parameters_preconditioner`.

## 2026-11-21 — The receivers' side of the illumination

**Question.** The preconditioner divides by the sources' side of the illumination, the
forward wavefield's energy $I_s$ at each node [@shin2001], which leaves out the receivers'
Green's functions; without fixing the near-surface, the updates still pile up around the
receivers (the L-BFGS entry). Can the receivers' side be added cheaply, and does it help?

**Method** (`receiver_runs`, `Inversion::receiver_energy`). In the Born approximation the
Gauss–Newton Hessian's diagonal is $\sum_s \sum_a w_a \sum_t (\partial d_{s,a} / \partial m)^2$,
which for pulses of similar spectra is about $I_s(n)\, I_r(n)$ with
$I_r(n) = \sum_a w_a \sum_t |G_a(n, t)|^2$, $G_a$ the waves sent from receiver component $a$
[@plessix2004, whose "type 1" weights, assuming $I_r$ constant, are Shin et al.'s]. Sending
from every component at once with random signs $\varepsilon_a = \pm 1$, as encoded simultaneous
sources [@krebs2009], gives $|\sum_a \varepsilon_a \sqrt{w_a} G_a|^2$, whose expectation is
$I_r$: the cross terms average out. Each run injects the first shot's wavelet through
`Solver::adjoint_op`, as the adjoint run injects residuals, so velocity and pressure
receivers weigh as in the gradient, with $w_a$ each component's weight in the misfit
relative to the largest, averaged over the shots; signs come from SplitMix64 [@steele2014],
seeded by the stage. The estimate, averaged over `receiver_runs` runs, is made at each
stage's start in the model as it stands and held; the preconditioner becomes
$w_c / (I_s I_r / \max + \epsilon)$. Each run costs a forward run, so 8 runs cost about two
fifths of an iteration of this two-shot survey, and less with more shots. A unit test checks
the estimator: with the signs of a 4 × 4 Hadamard matrix's rows, four runs average to the
sum of the four components sent alone to $10^{-5}$ of the largest. A research agent compared
the estimate with the exact sum of 150 single-receiver runs: the log-standard deviation over
the free nodes was 0.36 for 1 run, 0.215 for 4 and 0.099 for 16 in a homogeneous model, and
an analytic $\sum_r 1 / r^2$ missed the depth decay of a layered one by about twofold over
100 m.

**Experiment** (`just study receivers_side`). The sphere survey ($v_p$, $v_s$), 5 iterations:

| | L2 left | $v_s$ error | $v_p$ error |
|---|---|---|---|
| nothing fixed, sources' side | 14.1% | 92.3% | 100.5% |
| nothing fixed, both sides, 2 runs | 8.8% | 87.3% | 100.7% |
| nothing fixed, both sides, 8 runs | 9.5% | 88.6% | 100.7% |
| top 60 m fixed, sources' side | 6.5% | 82.8% | 100.9% |
| top 60 m fixed, both sides, 8 runs | 6.7% | 82.2% | 101.1% |

With nothing fixed, the receivers' side takes over part of what fixing the top does: a third
less misfit and a better $v_s$ anomaly. The estimate's accuracy hardly matters (2 and 8 runs
alike; the research agent found the exact sum and an analytic one within 0.2% of misfit of
each other). With the top fixed, where the receivers' factor varies only 4–8-fold over the
free nodes, it changes nothing beyond noise. The source side is still recomputed every
iteration and the receiver side once per stage.

**Decision.** An option, off by default (`receiver_runs = 0`) so the baselines stand; use it
when the near-surface can't be fixed. 2–8 runs are enough.

**Reproduce:** `just study receivers_side` (about 4 minutes); the unit test
`the_receivers_side_adds_each_receivers_energy`.

## 2026-11-21 — Review of the misfits, stages and preconditioners

**Method.** An adversarial review of this branch's six commits: four reviewers (the misfits'
mathematics; stages and settings; scaling and the receivers' side; documentation and
citations), each finding then handed to a separate agent told to refute it. 21 findings, 19
confirmed (14 distinct, some found twice), 2 refuted.

**Results.** None concerned a gradient: every derivative the reviewers checked, by
derivation or by finite differences, held. Confirmed and fixed:

- *Receivers' side under the time shifts and phases.* Those misfits scale every trace by its
  own amplitude, so their adjoint sources, and the Gauss–Newton diagonal, weigh a trace about
  1/its energy, while the receivers' side weighed each component 1: pressure, $10^6$ times
  velocity, took over the estimate. Each trace now has its own weight
  (`Misfit::receiver_weights`: L2's as before, $1/\sum \dot d^2$ for the time shifts,
  $1 / (E \cdot \text{traces measured})$ for the phases). The previous entry's runs used L2, so
  its numbers stand; its sentence that receivers "weigh as in the gradient" held only for L2.
- *End padding near the Nyquist frequency.* The number of zeros came from the analog
  prototype's decay, which the bilinear transform slows near the Nyquist frequency; it now
  follows the digital filter's largest pole radius $r$, $r^M < 10^{-6}$ with 10% margin (2107
  samples at 3 Hz, 1 ms, order 4, where the entry on filtering up to the record's end has
  2091), and corners above 0.8 of the Nyquist frequency are refused.
- *Memory.* The phase misfit's kernels and the misfits' weights weren't counted; the plan now
  works out each stage's misfit arrays (`Misfit::held_bytes`) and takes the largest, and
  counts the preconditioner only when an inverted parameter's factor differs from 1.
- *Robustness.* One-sample traces with `max_shift` set panicked in any misfit; scale factors
  weren't checked (a negative one would step uphill); a stage that took no step was missing
  from `inversion.json`.
- *Documentation.* Only the scale factors' ratios matter (L-BFGS's $\gamma$ and the first
  step's scaling absorb a common factor), which the docs now say. In the entry on two test
  inversions, the slow start's far-offset S waves come about a full period late (79 ms), not
  half (P waves 43 ms; S half a period at about 220 m), so L2 there faced cycle skipping in
  the S waves, and still lowered its misfit, near the sources and receivers. Corrected in
  place: 42 traces, not 36, in the stages entry; the phase test's shifted synthetic is a
  tenth of a period off and has an extra arrival; the README's "every trace alike" leaves out
  quiet traces; `just study sphere` also ran the density study, so the studies are renamed
  (`misfits_on_a_sphere`, `density_scaling`).

Refuted: that commit b3a9943's "28–39%" contradicts the 45% in the log (the commit quotes a
research prototype's range, the log our own test); that the first misfit entry describes the
filter as unpadded (it was, at the time; the padding entry follows it).

**Reproduce:** the unit tests `receiver_weights_follow_the_adjoint_sources`,
`pads_enough_near_the_nyquist_frequency`, `short_traces_are_refused_only_where_they_must_be`,
`counts_what_it_holds`, `counts_what_an_inversion_allocates` and
`scale_multiplies_each_parameters_preconditioner`; `tests/cli.rs`'s invert test.

## 2026-11-20 — Marmousi2

**Question.** How fast, and how large, are runs on a realistic model? Marmousi2
[@martin2006], the elastic and extended successor of Marmousi [@versteeg1994]: forward and
gradient runs at orders 4 and 8, their speed and memory against what `memory` plans.

**Data.** Three SEG-Y files (vp, vs, density), each 155,653,444 bytes: 13,601 traces of
2,801 samples, IBM floats (format 1), km/s and g/cm³, from the Madagascar project's mirror
(`https://www.ahay.org/data/marm2/`); the SEG wiki's S3 link answered 403 and its licence
page could not be read. SHA-256 sums in `examples/marmousi2/marmousi2.sha256`. The headers
don't record the spacing; 1.25 m in both directions gives the published 17 × 3.5 km. Water
fills the first 361 samples (to 450 m) everywhere; $v_p$ spans 1,028–4,700 m/s, $\rho$
1,010–2,627 kg/m³, and $v_s$ is as low as 270 m/s in the soft sediments under the seafloor
(291–500 m/s down to about 1 km, $v_p/v_s \approx 4$–5).

**Method.** `vibe-rations extrude` (`src/section.rs`) averages each property over the
node's cell, $h \times h$ centred on it: $\rho$ arithmetically, the moduli $\rho v_p^2$ and
$\rho v_s^2$ harmonically, the long-wave averages across fine layers [@backus1962]. A node
is fluid when most of its cell is; Backus's average would make fluid every node a water
sample reaches and move the seafloor down by up to half a node. At 25 m the seafloor falls
between the nodes at 450 m (water) and 475 m (the first solid row), the slowest $v_s$ is
303 m/s and $v_p$ keeps its range. The section is repeated along $y$: 41 nodes, 9 of them
outside 16-node layers, enough for receivers at the middle plane. For an inversion,
`--smooth` smooths the solid part by a normalised convolution over the solid nodes only, so
the water stays sharp (a Gaussian, $\sigma = 250$ m, takes $v_s$'s minimum to 407 m/s).

- Whole section (`examples/marmousi2/marmousi2.toml`): $681 \times 41 \times 141$ = 3.94 M
  nodes, an explosion 50 m below the surface at $x = 8.5$ km, Ricker at 1.2 Hz (4.0 points
  per shortest wavelength at 3 Hz), 641 ocean-bottom nodes ($v_x$, $v_z$) on the first solid
  row, 6 s.
- Central 6 km ($x$ = 6–12 km; `central-true.toml`, `central.toml`): $241 \times 41 \times
  141$ = 1.39 M nodes, five shots 1 km apart, 201 receivers, 3.5 s at a pinned
  $\Delta t = 2$ ms (1,750 steps), the operator pinned (`optimised_for = 4.2`) and the layers
  too (`pml_vp_max`), so observed and synthetic traces share their numerics. The gradient is
  of the smoothed model ($v_p$, $v_s$; true $\rho$) against the true model's traces, all five
  shots fired at once.

`just marmousi2-bench` (`examples/marmousi2/bench.sh`) runs each on the dev container's four
cores (Apple M1 Max, Colima VM with 8 GiB, nothing else running) and measures wall time and
peak resident memory; the forward speed is the run's own count of interior nodes times steps
over stepping time. It ran twice, a reboot apart; the ranges below are the two runs, and the
memory was the same both times.

**Results.**

| Run | Nodes | Steps | Stepping | Wall | Peak memory | Planned |
|---|---|---|---|---|---|---|
| Forward, whole section, order 8 | 3.94 M | 3,034 | 178–181 Mcell/s | 67.8–69.1 s | 425 MiB | 471 MiB |
| Forward, whole section, order 4 | 3.94 M | 2,694 | 258–271 Mcell/s | 40.5–42.6 s | 420 MiB | 433 MiB |
| Forward, central, order 8 | 1.39 M | 1,750 | 160–165 Mcell/s | 15.1–15.5 s | 162 MiB | 169 MiB |
| Forward, central, order 4 | 1.39 M | 1,750 | 211–222 Mcell/s | 11.8–12.4 s | 159 MiB | 155 MiB |
| Gradient, central, order 8 | 1.39 M | 1,750 | | 68.0–71.0 s | 4,396 MiB | 4,372 MiB |
| Gradient, central, order 4 | 1.39 M | 1,750 | | 51.7–53.2 s | 3,998 MiB | 3,953 MiB |

- *Speed.* Order 8 steps the whole section at 178–181 Mcell/s and order 4 at 258–271, a
  little above the 160 and 220 the examples gave (README, "Accuracy"). The central part is
  slower, 160–165 and 211–222, because a larger share of it is in the absorbing layers (along $x$, 32 of 241
  nodes against 32 of 681; along $y$, 32 of 41 in both), whose memory variables cost extra.
  Order 4 at $C = 0.85$ takes a longer step (2.23 ms against 1.98), so its run takes 60–62%
  of order 8's time. It is no bargain here: at 4.0 points per shortest wavelength it is outside
  its range (it warns below 5). For order 8's accuracy it needs 8–9 points per wavelength
  where order 8 needs 4.5 (2026-11-20, "Stencil order and time step"): on this 2.5D grid
  $(8.5/4.5)^3 \approx 6.7$ times the node-steps ($n_x$, $n_z$ and the steps grow as $1/h$;
  $n_y$ is set by the layers), which its 1.45–1.5 times faster stepping and 1.13 times longer
  step bring to about 4 times order 8's time.
- *Gradients* take 4.5–4.6 (order 8) and 4.3–4.4 (order 4) forward runs: the forward run, its replay
  from checkpoints, the adjoint run and the strains' correlations, besides setting up two
  solvers and writing the results. They hold 26 times the forward run's memory (checkpoints
  2.23 GiB and the replayed segment 1.50 GiB of the 4.27; 24 checkpoints, every 73 steps). The
  whole section's gradient would need 15 GiB (32 checkpoints, 8.05 GiB; a segment of 97
  steps, 5.45 GiB) against the forward run's 471 MiB, more than the container's 7 GiB:
  `gradient` refuses it before allocating anything.
- *Memory.* Forward runs peak between 10% below the plan and 3% (4 MiB) above it, gradient
  runs 24 and 45 MiB (0.5% and 1.1%) above. The plan counts what is allocated, so pages never
  written (zeros the allocator hands out lazily) aren't resident; the process itself (the
  program, threads' stacks, the allocator's arenas) is, and the plan leaves it out as "a few
  MiB".
- *The wavefield* (`marmousi2.toml`, with snapshots: 72 s) stays bounded: its peak falls
  from $2.9 \times 10^{-2}$ m/s near the source at 0.8 s to $1.3 \times 10^{-5}$ at 6 s. Most
  of the energy left at the end travels as Scholte and S waves in the slow sediments under
  the seafloor.
- *The gradient* sits almost entirely in the top few hundred metres below the seafloor, where
  those waves travel, and for $v_s$ its inner product with the true update,
  $-\nabla_{v_s} \cdot (v_{s,\text{true}} - v_{s,\text{start}})$, is negative.

**Inversion.** Five L-BFGS iterations of `central.toml` ($v_p$ and $v_s$, 395,010 unknowns;
the water and the seafloor's first solid row fixed; illumination preconditioning and
balanced components, the defaults) against `central-true.toml`'s five shots took 40 minutes:
340 s for the starting misfit and gradient, then about 410 s an iteration, five gradient runs
and five forward runs for the line search, which took the full step at the first try every
time. `memory --invert` planned 4.41 GiB. The misfit fell to 97.2%, 83.7%, 73.3%, 64.0% and
57.9% of the start's, but the model came no nearer the truth: over the free nodes
$\lVert m - m_\text{true} \rVert / \lVert m_0 - m_\text{true} \rVert$ is 1.001 for $v_p$ and
1.004 for $v_s$, whose start is off by 11.5% and 21.4% (RMS). By depth, with the cosine
between the update $m - m_0$ and the true one $m_\text{true} - m_0$:

| Depth | $v_p$ error ratio | cosine | $v_s$ error ratio | cosine |
|---|---|---|---|---|
| 500–750 m | 0.900 | +0.44 | 0.973 | +0.25 |
| 750–1000 m | 0.994 | +0.12 | 1.095 | −0.15 |
| 1000–1500 m | 1.020 | −0.15 | 1.070 | −0.17 |
| 1500–2500 m | 1.001 | −0.02 | 0.999 | +0.04 |
| 2500–3100 m | 1.003 | −0.22 | 0.999 | +0.14 |

The updates are a few percent (RMS 2.5% for $v_p$ and 5.6% for $v_s$ in the top band, under
1% below 1.5 km) and blotchy where the true update is layered. In the first 250 m under the
seafloor both speeds move towards the truth; from 750 m to 1.5 km $v_s$ moves away from it;
deeper, nothing moves. That is what one would expect if the slow waves along the seafloor
dominate the misfit and the smoothed start predicts them a cycle or more off: taking 300 and
400 m/s for the sediments' S speed in the true and the smoothed model, their traveltime over
2.5 km differs by about 2 s, at a period of 0.8 s. How much of the misfit they carry was not
measured.

**Decision.** Marmousi2 is now one command away (`just marmousi2`), and
`vibe-rations extrude` makes model files from any 2D SEG-Y section. These numbers are the
benchmark to compare later speed-ups with. Gradients of the whole section need the forward
field rebuilt rather than stored (`feat/reconstruct`, not merged yet) or a machine with
16 GiB; the central part is the gradient and inversion test case meanwhile. The sediments'
303 m/s S waves set the grid, and the seafloor is where the cost and the gradient are. Plain
L2 on all the data from a smoothed start lowers the misfit without recovering the model, so
an inversion of Marmousi2's elastic data needs more: lower frequencies first
[@fichtner2013], the slow seafloor waves muted or down-weighted, a better shallow start, or
a misfit less prone to cycle skipping [@engquist2014; @yang2016] (`feat/misfits`).
`central.toml` is the test case for them, these five iterations the baseline.

**Reproduce:** `just in marmousi2`, then `just in marmousi2-bench` (about 10 minutes);
`just in run examples/marmousi2/marmousi2.toml` for the example with snapshots. The
inversion: `just in run examples/marmousi2/central-true.toml --shots --out
out/marmousi2/observed`, then `just in invert examples/marmousi2/central.toml` (40 minutes,
writing the model after each iteration to `out/marmousi2/central`).

## 2026-11-21 — Marmousi2 in the browser

**Question.** Can the web page run Marmousi2? The browser solver refused model files (a
browser has no files to read), and the whole section at 25 m, 41 nodes wide in $y$, is
47 MB of `.npy` to fetch.

**Method.** Model files may now be sections, shape (nz, nx), which a run repeats along $y$
(`Model::from_files`); `extrude` writes sections unless given `--ny`. `model::Files` says
where a configuration's files come from, a directory or bytes in memory, and `Model`,
`memory` and `Simulation` read either. In the page, the worker asks which files a
configuration names (`Simulator.modelFiles`), fetches them relative to `examples/`, and passes
them in (`ModelFiles`); served by `vibe-rations serve`, the page uploads them with the
configuration instead. `web/build.sh` copies each example's files next to it and leaves out
an example whose files are missing; the web image's `marmousi2` stage fetches Marmousi2 and
converts it first, so the hosted page has them. The model files moved from `data/` to
git-ignored directories beside the configurations, since the run server refuses paths with
`..`. Two examples are for the browser: the whole section decimated to 50 m
(`marmousi2-50m.toml`: cells of $40 \times 40$ samples, $341 \times 41 \times 71$ = 0.99 M
nodes, $v_s$ from 321 m/s, so a Ricker at 0.6 Hz for 4.3 points per wavelength at 1.5 Hz,
8 s in 2,019 steps) and the central 6 km at 25 m (`marmousi2-central.toml`: 1.39 M nodes,
1.2 Hz, 4 s in 2,020 steps). Both ran in the Claude app's built-in browser pane (10 threads,
Apple M1 Max, the page visible), with live pictures, timed from Run to the last step.

**Results.**

| Example | Files | Memory | Speed | Run |
|---|---|---|---|---|
| `marmousi2-50m` | 290 KB | 129 MiB | 162–174 Mcell/s | 14.9 s |
| `marmousi2-central` | 408 KB | 170 MiB | 185 Mcell/s | 20.9 s |
| `marmousi2-50m`, page served by `vibe-rations serve` (4 threads in the container) | uploaded | | 152 Mcell/s | 14.5 s |

As sections the whole section at 25 m is 1.15 MB (47 MB as the grid). Set up from its
sections, `examples/marmousi2/marmousi2.toml` gets the same time step, steps and memory plan
(471 MiB) as from the grid, and a run from sections in memory records the same traces, bit for
bit, as the same model given as a layer (`runs_model_files_it_is_given`). Setting up takes
0.3–0.4 s in the page once the files are fetched. Decimating to 50 m halves the frequency the
grid holds (the sediments' $v_s$ barely changes: 321 m/s at 50 m, 303 at 25 m), so the
whole section at 50 m resolves less than the central part at 25 m, at about the same cost.

**Decision.** Examples may take model files, and the hosted page carries Marmousi2's two:
the decimated whole and the central part at full resolution. The whole section at 25 m
(3.94 M nodes, 3,034 steps) would fit a browser too (471 MiB), at these speeds in about a
minute on ten threads, but is left to the command line. The hosted page redistributes Marmousi2-derived
data; its licence (SEG wiki) could not be read, so that is the maintainer's call, made
2026-11-21.

**Reproduce:** `just in marmousi2`, `just in web`, `just serve`, then open
`http://localhost:8088/?example=marmousi2-50m` (or `marmousi2-central`) and Run; the page
shows speed and steps. `just in unit runs_model_files_it_is_given`.

## 2026-11-21 — Mutes and windows

**Question.** Marmousi2's five L2 iterations lowered the misfit without approaching the model,
and the suspects are the slow waves along the seafloor (2026-11-20, "Marmousi2"); the time
shifts need single arrivals, which whole traces with several don't give (2026-11-21, open
questions). Can the inversion weigh the data by time and offset, mute or window, and keep its
gradient exact?

**Literature** (two research agents; Crossref for every reference, the papers read where
noted in the bibliography). Mutes and time windows before the misfit are old practice: Shipp &
Singh muted multiples behind a line in offset and windowed by offset and time stage by stage
[@shipp2002]. For ocean-bottom data, Warner et al. muted the Scholte waves at short offsets
with "a simple mute because that allows us to be certain that we apply identical processes to
field and synthetic data" [@warner2013]; Prieux et al. saw Scholte waves slower than 350 m/s on
every component of Valhall's data and left them unmodelled [@prieux2013b]. Frequency-domain
codes, which can't window, damp: $e^{-(t - t_0)/\tau}$ from the first arrival
[@brenders2007; @brossier2009; @prieux2013], which "limits the offset range over which surface
waves are seen" [@brossier2009], relaxed over the stages to bring surface waves back in
[@romdhane2011]. Adjoint tomography windows single arrivals automatically, but on the
synthetic and anew for each model [@maggi2009], and leaves the processing's transpose
implicit [@liu2006]. A second agent read the code of DENISE Black-Edition (commit b07d81d;
the code of [@kohn2012]), SeisFlows (main d084262 and legacy 46a9604; [@modrak2018]), LASIF
2.0 (568071f; [@krischer2015]) and Pyadjoint (907cd8a, which has no paper): all filter first
and window afterwards, and none carries both through the adjoint source exactly (DENISE
injects $W r$ where its misfit has $W^2$).

**Method** (`[[inversion.mute]]`, `[[inversion.stage.mute]]`, `misfit::mute_weight`). A mute
keeps one side of a line $t = x / v + t_0$, $x$ the horizontal offset between the nodes source
and receiver snap to, multiplies the other by a floor $w$ (0 removes it), and goes from one to
the other over a taper, a half cosine or an exponential $e^{-\tau/T}$ (the time damping above,
from a line instead of picks); several multiply, and two make a window. The weights $M$ are
fixed by the survey and applied to observed and synthetic traces alike, so the misfit is
$\chi(F M s, F M d)$ with $F$ the stage's filter, and its adjoint source is
$M F\, \partial\chi$. Horizontal offset, not slant distance: in the second agent's runs of this solver the slow
seafloor wave from a source 400 m deep and one 50 m deep lined up in horizontal offset (lags
$-0.11$ to $+0.09$ s at 0.2–1.3 km) where slant distance predicted 0.22–0.85 s. Weights and
quiet traces are judged on the muted traces, from the observed ones only.

*The order.* As first written, the mute came after the filter, as in every code read. The
second agent's prototype found that order leaks, and `mute_study` reproduces it here: a 1.2 Hz
Ricker the synthetic has 0.100 s late, a ten times stronger arrival behind it (the synthetic's
0.3 s early), a mute keeping what comes before 4 s with a 0.42 s taper, a 0.6 Hz corner.
Filtering first, the zero-phase filter smears the strong arrival back across the line, where
the mute can't reach it, and the shift came out $-0.095$ s; muting first, $+0.100$ s. The
prototype also found filtering first lengthens the kept arrival into the taper, which clips it
(4.9% against $5 \times 10^{-10}$). So mutes come first (`the_mute_comes_before_the_filter`).
Even so the line and its taper must end before the muted arrival begins: with a whole period's
taper (0.83 s) the strong arrival's front reached into it, and the shift came out $+0.129$ s
muting first ($-0.153$ filtering first).

**Results.**

- $\langle F M x, y\rangle = \langle x, M F y\rangle$ to $10^{-12}$
  (`muting_then_filtering_is_transposed_exactly`); a change of the synthetic where it is muted, with or
  without a filter, changes neither the misfit nor the adjoint source, and where it is
  down-weighted to $w$ it counts $w^2$ (`muted_samples_do_not_count`); every misfit, filtered
  or not, with a window, agrees with finite differences through `Misfit`.
- Through the inversion (`the_mutes_keep_the_gradient_exact`, the model of the earlier checks):
  filtered L2 with the late arrivals down-weighted to a fifth, $8.7 \times 10^{-7}$ at
  $h = 10^{-2}$ (with the mute after the filter it had been $1.5 \times 10^{-5}$, and up to
  $3.8 \times 10^{-5}$ at smaller steps); time shifts in a window, $2.6 \times 10^{-5}$ at
  $h = 10^{-3}$, their round-off floor. The window changes what they measure: the change
  predicted down the gradient is $-9.47 \times 10^{-5}$ against $-1.41 \times 10^{-4}$ without.
- The memory plan counts the muted copy of the observed traces and the offsets
  (`Misfit::held_bytes`), and still equals what an inversion holds with a mute.

**Decision.** Mutes before the filter, fixed by the configuration, horizontal offsets. The taper
at least half the dominant period: for an arrival on the line, a shift of 0.100 s came out
0.048, 0.068, 0.088, 0.097 and 0.099 s with tapers of 0.01, 0.25, 0.5, 1 and 2 periods as
recorded, and 0.465, 0.221, 0.132, 0.130 and 0.113 s with the 0.6 Hz filter after the mute,
which lengthens the clipped arrival: on filtered traces a mute should not cut through an arrival
whose shift is wanted (`mute_study`). `delay` includes the wavelet's own (1.2/$f_0$ for a
Ricker). For the time shifts a floor must stay far below the kept arrival's amplitude over the
muted one's: behind a kept arrival, a ten times stronger one the same in both traces pulled the
0.100 s shift to 0.099, 0.093, 0.050 and 0.009 s at floors of 0.01, 0.03, 0.1 and 0.3. Windows picked on
the synthetics, as FLEXWIN's, would make the misfit jump between models; picked on the
observed data, or fixed per stage, they would not, which is what these mutes are. Next: the
local session tries them on Marmousi2's seafloor waves.

**Review.** An adversarial review (three reviewers, a skeptic per finding; 12 confirmed, 9 of
them found twice, 3 refuted) found no error in a gradient. Fixed: the L2 misfit's weights on
the receivers' side of the illumination ignored the mutes, so a receiver muted entirely still
sent waves out at full weight; they are now its weight times the trace's mean squared mute
weight. The README's window had a floor of 0.1, which the numbers above warn against (now
0.01); four new entries in the bibliography had a stray comma; docs and the memory report
spoke of a filtered copy where it may be muted, and left out the offsets. It also found, on
main before this branch, that the page's Gradient failed for any configuration with stages:
the memory estimate, made first, refused the iterations the page writes beside them
(`InversionConfig::gradient_only` now serves the estimate and the view alike).

**Reproduce:** `just unit misfit`; `just physics mutes_keep`; the numbers above,
`cargo test --release --lib mute_study -- --ignored --nocapture`.

## 2026-11-21 — Where Marmousi2's misfit lies

**Question.** Five L2 iterations of `examples/marmousi2/central.toml` from its start smoothed
over 250 m lowered the misfit to 57.9% without bringing the model nearer the truth, and moved
$v_s$ away from it between 750 m and 1.5 km (2026-11-20, "Marmousi2"). The suspected cause is
the slow waves along the seafloor (Scholte and S waves in the sediments, about 300 m/s in the
truth, 400 m/s in the start), which the start predicts a cycle or more off. How much of the
misfit, and of its gradient, do they carry?

**Method** (`studies/marmousi2_study.rs`, `misfit_by_arrival`). For the start against the true
model's five shots, the balanced L2 misfit, as the inversion measures it
($\tfrac12 \sum_c w_c \sum (d - d_\text{obs})^2$, $w_c$ the inverse of shot and component $c$'s
observed energy), is summed sample by sample into bins: before and after lines
$t = |\Delta x| / v + t_0$ for $v$ = 300, 400 and 500 m/s, by component, and by horizontal
offset. $t_0 = 0.87$ s is the earliest a slow wave can leave the seafloor below the source: the
Ricker's peak ($1.2 / f_0 = 1.0$ s) less half a period, plus the 425 m of water at 1500 m/s. The
records are 3.5 s long, so such a wave stays in them out to an offset of 0.8 km at 300 m/s and
1.3 km at 500. The gradient is linear in the residuals, so the gradient of the residuals before
the 400 m/s line (the rest zeroed) and the whole gradient give the part after the line as the
difference, two gradient runs per shot. Each part is taken relative ($m_0\, \partial\chi /
\partial m$) at the free nodes, as the inversion's unknowns are, and reported by depth band:
its norm, and the cosine of its descent direction $-\nabla$ with the true update
$m_\text{true} / m_0 - 1$. These are the raw gradients; the inversion divides them by the
source-side illumination [@shin2001], which raises the deep ones.

**Results.** The misfit (0.660 in all; by shot from $x$ = 1 to 5 km 0.057, 0.090, 0.140,
0.255 and 0.119):

| Split | Share |
|---|---|
| before / after $t = \lvert\Delta x\rvert / 300 + 0.87$ | 61.5% / 38.5% |
| before / after $t = \lvert\Delta x\rvert / 400 + 0.87$ | 47.2% / 52.8% |
| before / after $t = \lvert\Delta x\rvert / 500 + 0.87$ | 35.1% / 64.9% |
| $v_x$ / $v_z$ | 76.7% / 23.3% |
| offset 0–1 / 1–2 / 2–3 / over 3 km | 81.4% / 13.5% / 3.8% / 1.3% |

The gradient split at 400 m/s, norm and cosine with the true update by depth band:

| | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|
| $v_p$, before the line | $6.8 \times 10^{-3}$, +0.47 | $1.4 \times 10^{-3}$, +0.28 | $4.8 \times 10^{-4}$, −0.05 | $8.2 \times 10^{-5}$, +0.04 | $4.6 \times 10^{-6}$, −0.14 |
| $v_p$, after it | $3.6 \times 10^{-3}$, −0.04 | $1.2 \times 10^{-3}$, −0.27 | $7.5 \times 10^{-4}$, −0.17 | $7.6 \times 10^{-5}$, +0.01 | $6.6 \times 10^{-6}$, −0.13 |
| $v_p$, all | $8.2 \times 10^{-3}$, +0.37 | $1.8 \times 10^{-3}$, +0.04 | $9.4 \times 10^{-4}$, −0.16 | $1.3 \times 10^{-4}$, +0.03 | $9.9 \times 10^{-6}$, −0.15 |
| $v_s$, before the line | $1.7 \times 10^{-2}$, +0.13 | $2.4 \times 10^{-3}$, +0.01 | $1.1 \times 10^{-3}$, −0.20 | $1.9 \times 10^{-4}$, +0.01 | $3.3 \times 10^{-6}$, +0.15 |
| $v_s$, after it | $1.8 \times 10^{-2}$, +0.03 | $8.6 \times 10^{-3}$, −0.12 | $5.2 \times 10^{-3}$, −0.17 | $4.4 \times 10^{-4}$, −0.05 | $4.1 \times 10^{-6}$, +0.16 |
| $v_s$, all | $3.0 \times 10^{-2}$, +0.10 | $9.5 \times 10^{-3}$, −0.10 | $5.7 \times 10^{-3}$, −0.19 | $5.5 \times 10^{-4}$, −0.03 | $6.5 \times 10^{-6}$, +0.18 |

- *Where the misfit is.* Four fifths of it is within 1 km of the source, three quarters on the
  horizontal component, and more than half after the 400 m/s line: slow, horizontally
  polarised waves at near offsets, which is what Scholte and S waves in soft sediments under a
  fluid look like. The balance weighs components, not offsets, so the loud near offsets
  dominate. More than a third comes even after the 300 m/s line: the truth's slowest
  arrivals, and the coda of reverberations in the sediments.
- *Where its gradient points.* Between 750 m and 1.5 km the residuals after the line carry
  3.5 and 4.8 times the $v_s$ gradient that the earlier ones do, and point away from the truth
  (cosines −0.12 and −0.17): the whole gradient there does too (−0.10, −0.19), which is where
  the baseline's $v_s$ moved away. The earlier residuals' gradient points towards the truth in
  the top kilometre, clearly for $v_p$ (+0.47, +0.28), weakly for $v_s$ (+0.13, +0.01), but
  away for $v_s$ at 1–1.5 km too (−0.20). Below 1.5 km both are 10–1000 times smaller and
  their cosines close to zero: these 1.2 Hz data from 5 km of ocean-bottom nodes barely see
  it.
- The total's cosines match the baseline inversion's by band in sign (2026-11-20 table: $v_s$
  +0.25, −0.15, −0.17 in the top three bands), so its first gradient already decided the
  outcome.

**Decision.** The slow waves are the obstacle, as suspected: they carry most of the misfit and
the wrong-signed part of the gradient below 750 m. Muting or down-weighting them by arrival
time (`feat/mutes`, not yet on main) is the direct remedy; meanwhile the tools on main are run
in the order this suggests (next entries): L2 again in the study's own measure, as the
reference; frequency stages from 0.6 Hz, whose 1.7 s period comes nearer the slow waves'
roughly 2 s of delay [@bunks1995; @fichtner2013]; then time shifts and the phase misfit
[@luo1991; @fichtner2008], whose single-arrival assumption the overlapping slow waves at
near offsets break, so they are expected to do least.

**Reproduce:** `just in marmousi2`, then `just in marmousi2-study misfit_by_arrival` (15
minutes on four cores: 78 s for the observed traces, 706 s for the gradients).

## 2026-11-21 — Marmousi2: frequency stages against L2

**Question.** The slow seafloor waves carry most of the start's misfit, and the part of its
gradient that points away from the truth between 750 m and 1.5 km (previous entry). Does
inverting the low frequencies first, whose longer periods come nearer those waves' delay
[@bunks1995; @fichtner2013], keep the inversion from following them?

**Method** (`studies/marmousi2_study.rs`; `l2`, `frequency_stages`). From the start smoothed over
250 m, five iterations each, $v_p$ and $v_s$, the water and the first solid row fixed,
illumination preconditioning and balanced components (`central.toml`'s settings):

- *L2*: the baseline, rerun in the study, which measures after each stage the balanced L2
  misfit of all the data (the same scale for every variant) and, by depth band, the error
  ratio $\lVert m - m_\text{true} \rVert / \lVert m_0 - m_\text{true} \rVert$ and the cosine of
  $m - m_0$ with $m_\text{true} - m_0$.
- *Stages*: L2 below 0.6 Hz (two iterations), below 1.0 Hz (two), then all (one); the source is
  a 1.2 Hz Ricker, whose spectrum peaks at 1.2 Hz and falls to half by about 0.6 and 2 Hz. The
  0.6 Hz corner's period, 1.7 s, is half the record; each stage starts afresh (L-BFGS forgets
  its pairs, its first step is capped at 2% again) at the cost of a gradient run per shot.

**Results.** Error ratio and cosine by depth band after five iterations:

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| L2 | 57.9% | $v_p$ | 0.900, +0.44 | 0.994, +0.12 | 1.020, −0.15 | 1.001, −0.02 | 1.003, −0.24 |
| | | $v_s$ | 0.973, +0.25 | 1.095, −0.15 | 1.070, −0.17 | 0.999, +0.04 | 0.999, +0.15 |
| 0.6 Hz (2) | 97.9% | $v_p$ | 0.992, +0.28 | 0.998, +0.07 | 1.015, −0.21 | 0.999, +0.05 | 1.001, −0.07 |
| | | $v_s$ | 0.970, +0.39 | 0.988, +0.16 | 1.029, −0.12 | 1.009, −0.07 | 1.000, +0.06 |
| then 1.0 Hz (2) | 94.9% | $v_p$ | 0.979, +0.35 | 1.000, +0.01 | 1.019, −0.21 | 0.999, +0.05 | 1.001, −0.09 |
| | | $v_s$ | 0.947, +0.43 | 0.985, +0.17 | 1.043, −0.13 | 1.010, −0.06 | 1.000, +0.06 |
| then all (1) | 93.2% | $v_p$ | 0.976, +0.39 | 1.001, +0.01 | 1.020, −0.22 | 0.999, +0.05 | 1.001, −0.09 |
| | | $v_s$ | 0.946, +0.43 | 0.987, +0.16 | 1.044, −0.14 | 1.010, −0.06 | 1.000, +0.07 |

Over every free node both end at 1.001 for $v_p$; $v_s$ at 1.004 (L2) and 1.007 (stages). The L2
rerun reproduces the baseline's misfits (97.2, 83.7, 73.3, 64.0, 57.9%) and its table to the
last digit (the deepest band now reaches 3125 m, the last free node, where it stopped at
3100). The stages took 3,467 s against L2's 2,634: two more stage starts.

- *Stages keep $v_s$ from turning away at 750–1000 m* (cosine +0.16 against −0.15, error ratio
  0.987 against 1.095) and improve it more in the top 250 m (0.946 against 0.973), but not
  below 1 km: 1000–1500 m still moves away, if less (1.044 against 1.070). Its cosine is the
  same from the first stage on, so the low frequencies already see it the wrong way.
- *They fit much less of the data* (93.2% of the L2 misfit against 57.9%) and do less for $v_p$
  at the top (0.976 against 0.900): of five iterations, four run on 0.6 and 1 Hz, where a 1.2
  Hz Ricker has little energy (after its first iteration the 0.6 Hz stage's own misfit, 1.86,
  is 2.8 times the full band's at the start, because the balance weights each stage's
  filtered data by its own, small, energy),
  and each stage's first step is held to 2%.
- Where the slow waves are more than about a period off (the first entry's 2 s at 0.8 s), even
  0.6 Hz isn't low enough: half a period at 0.6 Hz is 0.8 s, and the data have nothing much
  lower.

**Decision.** Frequency continuation helps where the slow waves are within reach of its lowest
band, and nowhere deeper; it costs fit and time. Five iterations aren't enough to tell where
it would end, but the cosine at 1000–1500 m stays negative through every stage, so more of
them would follow the wrong direction there too. The remedy has to take the slow waves out of
the misfit (`feat/mutes`), or start nearer them; the next entries try the time shifts and the
phase misfit, which this survey's overlapping arrivals at near offsets don't suit.

**Reproduce:** `just in marmousi2-study l2`, `just in marmousi2-study frequency_stages` (44
and 58 minutes on four cores); each stage's model in `out/marmousi2/study/<variant>/`.

## 2026-11-21 — Marmousi2: time shifts, then L2

**Question.** Cross-correlation time shifts measure a phase delay rather than a waveform
difference, so they don't cycle-skip as long as the shift is within the correlation's main
lobe [@luo1991]. Do three iterations of them, then two of L2, get further than L2 alone?

**Method** (`studies/marmousi2_study.rs`, `time_shifts_then_l2`). As in the previous entry, with
`misfit = "traveltime"` and `max_shift = 0.8` s (about a period of the 1.2 Hz Ricker) for three
iterations, then L2 for two.

**Results.**

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| time shifts (3) | 99.7% | $v_p$ | 0.997, +0.26 | 0.998, +0.37 | 1.000, −0.17 | 1.000, −0.07 | 1.000, −0.01 |
| | | $v_s$ | 1.001, −0.14 | 1.000, −0.03 | 1.000, +0.01 | 1.000, +0.10 | 1.000, +0.06 |
| then L2 (2) | 83.5% | $v_p$ | 0.958, +0.44 | 0.996, +0.10 | 1.005, −0.18 | 1.000, −0.05 | 1.001, −0.21 |
| | | $v_s$ | 0.990, +0.14 | 1.018, −0.13 | 1.016, −0.17 | 1.000, +0.02 | 1.000, +0.15 |

The time shifts' first iteration took the capped 2% step; in the next two their misfit fell
from 14.611 to 14.596 (0.1%), the line search cutting each step to 0.02 and 0.03 of the
L-BFGS direction after three trials (largest change 0.0% and 0.1%). The two L2 iterations
afterwards behave like L2's first two (83.5% here, 83.7% there, the same signs by band). 3,363 s
in all.

- *The time shifts barely move the model.* Their misfit, $\tfrac12 \sum \tau^2$ over 2,010
  traces, is 14.6, an RMS shift of 0.12 s, and its gradient predicts it only over tiny steps,
  most likely (not measured trace by trace) because each trace's shift is the parabola through its correlation's peak, continuous but with a
  derivative that jumps when the peak moves to another lag (2026-11-20, "Choosing the misfit,
  and frequency continuation"), and near offsets here hold several arrivals of similar size,
  the slow waves among them, whose correlation peaks trade places as the model changes.
- *Their direction is wrong where it matters for $v_s$*: −0.14 in the top band, where L2 and the
  stages go the right way.
- The shift assumes one arrival per trace [@luo1991]; at near offsets, where four fifths of the
  L2 misfit is, these traces have several. Windowing single arrivals (`feat/mutes`'s windows)
  is what the measure needs here.

**Decision.** Time shifts on whole traces don't help on this survey; don't spend iterations on
them before the windows exist. The prediction (2026-11-21, "Where Marmousi2's misfit lies") that
they would do least of the three holds so far; the phase misfit is next.

**Reproduce:** `just in marmousi2-study time_shifts_then_l2` (56 minutes on four cores).

## 2026-11-21 — Marmousi2: the phase misfit, then L2

**Question.** The time–frequency phase misfit compares the phases of the traces' local spectra,
weighted towards where the observed data have energy, and doesn't cycle-skip while each
phase difference is under $\pi$ [@fichtner2008]. Three iterations of it, then two of L2?

**Method** (`studies/marmousi2_study.rs`, `phase_then_l2`). As the previous entries, with
`misfit = "phase"` for three iterations (its scale $f_0$ is the sources' dominant frequency,
1.2 Hz, the stage being unfiltered), then L2 for two.

**Results.**

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| phase (3) | 95.4% | $v_p$ | 0.941, +0.50 | 0.949, +0.42 | 0.999, +0.05 | 1.002, −0.06 | 1.000, −0.00 |
| | | $v_s$ | 1.004, −0.06 | 1.005, −0.09 | 1.006, −0.27 | 1.000, +0.06 | 1.000, −0.02 |
| then L2 (2) | 80.0% | $v_p$ | 0.908, +0.53 | 0.951, +0.36 | 1.005, +0.00 | 1.002, −0.06 | 1.001, −0.07 |
| | | $v_s$ | 0.992, +0.12 | 1.026, −0.14 | 1.022, −0.21 | 0.999, +0.05 | 1.000, +0.03 |

Every step was the full one at the first trial; the phase misfit fell from 1.399 after its
first iteration to 1.214 after its third. 3,066 s in all.

- *The phase misfit moves $v_p$, and moves it right*: after three iterations it has the best
  $v_p$ of every variant below 750 m (0.949 at 750–1000 m, where L2 reaches 0.994 in five), and
  its cosines stay positive down to 1.5 km, where L2's and the stages' turn negative.
- *It leaves $v_s$ alone, slightly the wrong way* (−0.06 to −0.27), and two L2 iterations
  afterwards turn $v_s$ the way L2 does (−0.14, −0.21 below 750 m).
- A plausible reading, not tested: the phase weights each time–frequency cell by the observed
  data's energy there, but compares only phases, so the loud, slow, mispredicted arrivals at
  near offsets weigh less than in L2, and the P and early S arrivals, which see $v_p$, count
  for more.

**All four, after five iterations** ($v_p$ / $v_s$ error ratio):

| | L2 left | 500–750 m | 750–1000 m | 1000–1500 m |
|---|---|---|---|---|
| L2 | 57.9% | 0.900 / 0.973 | 0.994 / 1.095 | 1.020 / 1.070 |
| stages, 0.6 → 1 Hz → all | 93.2% | 0.976 / **0.946** | 1.001 / **0.987** | 1.020 / 1.044 |
| time shifts, then L2 | 83.5% | 0.958 / 0.990 | 0.996 / 1.018 | 1.005 / **1.016** |
| phase, then L2 | 80.0% | 0.908 / 0.992 | **0.951** / 1.026 | 1.005 / 1.022 |

None recovers $v_s$ below 1 km; each moves it away there, the time shifts least because they
hardly move anything. Below 1.5 km nothing changes by more than 0.3%.

**Decision.** For $v_s$, which the slow waves spoil, the stages are the best of the four; for
$v_p$, the phase misfit. The receivers' side of the illumination is tried with the stages
(next entry). The phase misfit's way with $v_p$ suggests running it before the stages, or
alone for $v_p$, once the slow waves are muted; that waits for `feat/mutes`.

**Reproduce:** `just in marmousi2-study phase_then_l2` (51 minutes on four cores).

## 2026-11-21 — Marmousi2: the stages with the receivers' side

**Question.** The frequency stages were the best of the four variants for $v_s$ (previous
entry). The receivers' side of the illumination (2026-11-21, "The receivers' side of the
illumination") divides the gradient by the energy that waves sent from the receivers leave at
each node too, which should even out how the 201 ocean-bottom nodes and the five sources weigh
the model. Does it help here?

**Method** (`studies/marmousi2_study.rs`, `stages_with_receivers_side`). The stages of the
"frequency stages" entry with `receiver_runs = 8`: at each stage's start, eight runs with every
receiver firing at once with random signs estimate the receivers' side, which multiplies the
source side in the preconditioner.

**Results.** Error ratio and cosine by depth band:

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| 0.6 Hz (2) | 98.6% | $v_p$ | 0.997, +0.28 | 0.999, +0.06 | 1.013, −0.20 | 1.000, −0.00 | 1.000, −0.00 |
| | | $v_s$ | 0.991, +0.19 | 0.992, +0.13 | 1.030, −0.14 | 1.003, −0.07 | 1.000, +0.07 |
| then 1.0 Hz (2) | 96.5% | $v_p$ | 0.986, +0.35 | 1.004, −0.05 | 1.025, −0.20 | 1.000, −0.00 | 1.000, −0.03 |
| | | $v_s$ | 0.981, +0.20 | 0.991, +0.16 | 1.072, −0.15 | 1.006, −0.07 | 1.000, +0.10 |
| then all (1) | 93.9% | $v_p$ | 0.984, +0.38 | 1.005, −0.05 | 1.027, −0.21 | 1.000, +0.00 | 1.000, −0.04 |
| | | $v_s$ | 0.979, +0.22 | 0.996, +0.14 | 1.076, −0.16 | 1.006, −0.07 | 1.000, +0.11 |

Against the stages alone after five iterations (93.2% of the L2 misfit; $v_p$ 0.976, 1.001,
1.020 and $v_s$ 0.946, 0.987, 1.044 in the top three bands), every band that moves is a little
worse. The receivers' side cost 142 s more to set up and 3,930 s in all, against 3,467.

- *It shifts the update downwards*, as it should: the top band, where the receivers sit and
  the source side alone is largest, moves less ($v_s$ 0.979 against 0.946), and 1000–1500 m
  more. But that band's gradient points away from the truth (2026-11-21, "Where Marmousi2's
  misfit lies"), so moving it more makes it worse ($v_s$ 1.076 against 1.044).
- The cosines are nearly the same with and without it (+0.22 against +0.43 at the top is the
  exception); a preconditioner rescales the update but can't turn a gradient that points the
  wrong way.

**Decision.** Not with this misfit: the receivers' side helps where the gradient is right
and the top would otherwise take every update; here the deeper gradient is wrong, because of
the slow waves. Retry it once they are muted (`feat/mutes`). Of the tools on main, the stages
remain the best for $v_s$ and the phase misfit for $v_p$, and neither recovers the model below
1 km in five iterations.

**Reproduce:** `just in marmousi2-study stages_with_receivers_side` (65 minutes on four cores).

## 2026-11-21 — Marmousi2: L2 with the slow seafloor waves muted

**Question.** The slow waves along the seafloor carry most of the start's misfit and turn its
gradient away from the truth below 750 m (2026-11-21, "Where Marmousi2's misfit lies"). Muting
them, as Warner et al. did with the Scholte waves of their ocean-bottom data [@warner2013]
and as Prieux et al. left them out of theirs [@prieux2013b], should leave a misfit whose
gradient points the right way. Does it, with L2 alone?

**Method** (`studies/marmousi2_study.rs`, `muted_l2`; `[[inversion.mute]]`, 2026-11-21, "Mutes
and windows"). As the earlier variants, five L2 iterations, with one mute in every stage: keep
what arrives before $t = |\Delta x| / 600\ \text{m/s} + 0.87$ s, over a half-cosine taper of
0.42 s (half the dominant period, the least the mutes' entry recommends) to zero. $t_0$ is the
earliest a slow wave can leave the seafloor below the source (the first entry); at 600 m/s the
weight is zero by the time the start's 400 m/s waves arrive at 0.5 km (2.12 s) and 0.4 s before
them at 1 km. The mute applies to observed and synthetic traces alike. The study still reports
the L2 misfit of *all* the data, muted or not.

**Results.**

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| L2 | 57.9% | $v_p$ | 0.900, +0.44 | 0.994, +0.12 | 1.020, −0.15 | 1.001, −0.02 | 1.003, −0.24 |
| | | $v_s$ | 0.973, +0.25 | 1.095, −0.15 | 1.070, −0.17 | 0.999, +0.04 | 0.999, +0.15 |
| L2, muted | 85.7% | $v_p$ | 0.916, +0.44 | 0.971, +0.35 | 0.999, +0.05 | 1.000, −0.03 | 1.001, −0.29 |
| | | $v_s$ | 0.970, +0.26 | 1.004, −0.05 | 1.001, −0.05 | 1.000, +0.04 | 1.000, +0.13 |

Over every free node: $v_p$ 0.999, $v_s$ 1.000 (L2: 1.001, 1.004). The muted misfit fell from
0.332 after the first iteration to 0.240 after the fifth, every step the full one at the first
trial. 2,769 s in all, as L2 (the mute costs nothing measurable).

- *Muting stops the damage.* $v_s$ below 750 m no longer moves away (1.004 and 1.001 against
  1.095 and 1.070); its cosines there are about zero (−0.05), so it barely moves at all, which
  says the waves left (P, and S waves faster than 600 m/s) see little $v_s$ at these depths.
- *$v_p$ gains.* At 750–1000 m it moves towards the truth as the phase misfit's did (0.971,
  cosine +0.35; the phase misfit's 0.951, L2's 0.994), and at 1000–1500 m it no longer turns away (0.999, +0.05, against 1.020, −0.15):
  the first variant whose $v_p$ is nearer the truth over every free node. The top band is a
  little behind L2's (0.916 against 0.900); the deepest band's cosine is negative in every
  variant (−0.24 to −0.29), a change of 0.1%.
- It fits less of the data (85.7% of the L2 misfit against 57.9%), as it should: the slow
  waves are still mispredicted, and no longer what the inversion fits.

**Decision.** Mute the slow seafloor waves: with them gone, L2 improves $v_p$ down to 1 km and
leaves $v_s$ unharmed. $v_s$ below 750 m needs data that see it, so the next runs try the mute
with the frequency stages (whose low frequencies helped $v_s$ at 750–1000 m before), and
down-weighting instead of removing.

**Reproduce:** `just in marmousi2-study muted_l2` (46 minutes on four cores).

## 2026-11-21 — Marmousi2: the stages with the slow waves muted

**Question.** Muting the slow seafloor waves kept L2 from turning $v_s$ away (previous entry),
and the frequency stages were the variant that improved $v_s$ at 750–1000 m (2026-11-21,
"Marmousi2: frequency stages against L2"). Together?

**Method** (`studies/marmousi2_study.rs`, `muted_stages`). The stages (L2 below 0.6 Hz for two
iterations, below 1 Hz for two, then all for one) with the previous entry's mute in every
stage. The mute comes before each stage's filter (2026-11-21, "Mutes and windows").

**Results.**

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| 0.6 Hz (2) | 94.0% | $v_p$ | 0.990, +0.23 | 0.999, +0.08 | 1.001, −0.15 | 1.000, +0.01 | 1.000, −0.12 |
| | | $v_s$ | 0.981, +0.25 | 1.005, −0.08 | 1.002, −0.10 | 1.000, −0.01 | 1.000, +0.10 |
| then 1.0 Hz (2) | 90.4% | $v_p$ | 0.980, +0.27 | 0.998, +0.12 | 1.003, −0.19 | 1.000, −0.01 | 1.000, −0.12 |
| | | $v_s$ | 0.967, +0.28 | 1.008, −0.09 | 1.004, −0.10 | 1.000, −0.01 | 1.000, +0.08 |
| then all (1) | 89.2% | $v_p$ | 0.972, +0.32 | 0.995, +0.19 | 1.003, −0.17 | 1.000, −0.02 | 1.000, −0.14 |
| | | $v_s$ | 0.966, +0.28 | 1.009, −0.09 | 1.004, −0.10 | 1.000, −0.01 | 1.000, +0.09 |

3,487 s in all, as the stages unmuted (3,467).

- *Behind muted L2 everywhere but $v_s$'s top band* ($v_p$ 0.972, 0.995 and 1.003 against
  0.916, 0.971 and 0.999; $v_s$ 0.966 against 0.970), for the same reasons as unmuted: four of
  the five iterations on frequencies where the source has little energy, each stage starting
  again at a 2% step.
- *The stages lose what made them worth having.* Unmuted, the 0.6 Hz stage turned $v_s$ the
  right way at 750–1000 m (0.988, +0.16); muted, it doesn't (1.005, −0.08). So it was the slow
  waves themselves, at frequencies low enough to be within half a cycle of the truth, that
  carried the right $v_s$ there, and the mute takes them out with the rest.

**Decision.** Muting and the stages don't add up as configured. What this points to is a
mute that depends on the stage: keep the slow waves at the lowest frequencies, where they are
within half a cycle and see $v_s$, and mute them above (`[[inversion.stage.mute]]`). That is a
follow-up variant, not run yet. Of the runs so far, muted L2 is the best for $v_p$ and leaves
$v_s$ unharmed; the unmuted stages are the best for $v_s$ above 1 km.

**Reproduce:** `just in marmousi2-study muted_stages` (58 minutes on four cores).

## 2026-11-21 — Marmousi2: down-weighting the slow waves instead

**Question.** Removing the slow seafloor waves helps L2 and takes the stages' low-frequency
$v_s$ information with them (previous two entries). Does keeping a little of them, a floor of
0.1 instead of 0, keep some of that information without the damage?

**Method** (`studies/marmousi2_study.rs`, `down_weighted_l2`, `down_weighted_stages`). The
previous entries' mute with `weight = 0.1`: past the line and its taper the traces are
multiplied by 0.1 rather than zeroed, which the L2 misfit counts as $0.1^2 = 1\%$
(2026-11-21, "Mutes and windows"). L2 for five iterations, and the stages.

**Results.** After five iterations ($v_p$ / $v_s$ error ratio; L2 misfit of all the data):

| | L2 left | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m |
|---|---|---|---|---|---|
| L2, muted | 85.7% | 0.916 / 0.970 | 0.971 / 1.004 | 0.999 / 1.001 | 1.000 / 1.000 |
| L2, down-weighted | 84.9% | 0.915 / 0.970 | 0.971 / 1.004 | 0.999 / 1.002 | 1.000 / 1.000 |
| stages, muted | 89.2% | 0.972 / 0.966 | 0.995 / 1.009 | 1.003 / 1.004 | 1.000 / 1.000 |
| stages, down-weighted | 89.3% | 0.972 / 0.963 | 0.995 / 1.009 | 1.004 / 1.005 | 1.000 / 1.000 |

The cosines differ by 0.03 at most. 2,709 and 3,507 s.

- *A floor of 0.1 is as good as removing them*, for better and worse: the slow waves' 1% share
  of the misfit is too small to steer it, and too small to carry the $v_s$ information the
  unmuted 0.6 Hz stage had. Somewhere between 0.1 and 1 they start to dominate again; that
  isn't measured.

**Decision.** For L2 on this survey, mute (or a floor this low; it makes no difference). The
$v_s$ the slow waves carry at low frequencies needs them in at full weight where they are
within half a cycle and out where they aren't: a mute per stage (`[[inversion.stage.mute]]`,
none in the 0.6 Hz stage), the follow-up the previous entry named.

**Reproduce:** `just in marmousi2-study down_weighted_l2`, `just in marmousi2-study
down_weighted_stages` (45 and 58 minutes on four cores).

## 2026-11-21 — The gradient against the exact kernels

**Question.** The finite-difference checks show that the gradient is that of the discrete
run, to its round-off (2026-11-20, the gradient entries). How far is that from the gradient
of the wave equation itself, and what sets the difference: the wavefields' dispersion, the
time step, the stencil, the residual the adjoint run starts from, or the grid's sampling of
the model? This is the roadmap's step 4 for dispersion, and two open questions: the accuracy
study repeated for gradients, and whether the time-dispersion transform, which takes the time
error out of the traces, takes it out of the gradient too.

**Method** (`studies/gradient_accuracy.rs`, `tests/common/stokes.rs`). In a homogeneous full
space ($v_p$ = 3000 m/s, $v_s$ = 1732 m/s, $\rho$ = 2500 kg/m³) a point force's displacement is
Stokes's solution [@aki2002, eq. 4.23]; `stokes` evaluates it for any time function and
differentiates it in space in closed form. For $\chi = \tfrac12 \int_0^T r(t)^2\, dt$, $r$ the
residual of one velocity component at the receiver, Born's approximation and reciprocity give
the kernels [@tromp2005; @liu2006; @fichtner2011]

$$
K_\rho = -\int \ddot{\mathbf u} \cdot \mathbf a \, d\tau, \qquad
K_\lambda = -\int (\nabla\cdot\mathbf a)(\nabla\cdot\mathbf u)\, d\tau, \qquad
K_\mu = -\int \partial_j a_i\, (\partial_j u_i + \partial_i u_j)\, d\tau,
$$

$\mathbf u$ the forward displacement and $\mathbf a(\tau)$ the velocity at time $T - \tau$ of a
force at the receiver whose time function is the residual reversed. Both are Stokes's
solution, so the kernels are time integrals of closed forms (trapezium rule every 1 ms; the
reversed residual is tabulated every 10 μs with its first three derivatives and its
integral, and interpolated by cubic Hermite polynomials). Checks (`the_reference_is_consistent`):
the velocity agrees with the physics tests' Stokes solution to $10^{-5}$, the spatial
derivatives with finite differences to $10^{-6}$, the table with the residual to $10^{-7}$.

A force of $10^9$ N (Ricker, 10 Hz) is recorded 720 m away: S, a force along $y$ with $v_y$
recorded along $x$ (broadside S, so the $v_s$ kernel); P, a force along $x$ with $v_x$ recorded
(P along its axis, so the $v_p$ kernel). 720 m is 4.2 dominant and 10.4 shortest S
wavelengths. The observed trace is Stokes's solution in a medium 2% faster, so the residual
is what an inversion sees: mostly a shift of 8 ms, a twelfth of a period. The grid reaches
360 m beyond source and receiver and to either side, inside 12 nodes of CPML; record 0.75 s,
after which the residual is below $10^{-6}$ of its peak.

The solver's gradient at a node, times the sample interval over the cell volume (the misfit
sums samples rather than integrating them, and a node stands for a cell), is compared in
three ways:

- *all*: against the exact kernel at the node;
- *fields*: against the exact correlations taken where the solver takes them and averaged as
  it averages the model (`Problem::grid_kernels`): $\rho$'s three components at the six
  velocity positions around the node, half each (arithmetic means); $\lambda$ and the normal
  part of $\mu$ at the node; $\mu$'s shear parts at the twelve shear-stress positions, a
  quarter each (harmonic means; Moczo et al.'s averaging [@moczo2002]). What differs here is
  the solver's wavefields: dispersion, the time step, the residual;
- *grid*: the second against the first, the staggered grid's sampling of the model, with exact
  fields.

On the horizontal plane through source and receiver, outside half a dominant S wavelength
(87 m) around both, where the kernels are singular: in the first Fresnel zone, where the
detour is under half a dominant wavelength [@spetzler2004], and on the whole plane; the
error is $\lVert g - k \rVert / \lVert k \rVert$ for the main parameter ($v_s$ for S, $v_p$ for
P) and the cosine. And along a smooth change, a Gaussian ($\sigma$ = 60 m, cut at $4\sigma$)
midway between them, relative ($v_s(1 + \delta)$): the derivative a line search uses, against
its exact value integrated on a 10 m grid (5 m changes it by $5 \times 10^{-6}$), split in the
same way (`Problem::grid_integral`).

**Results.** *S, the default scheme* (order 8, optimised coefficients, $C$ = 0.85, time error
removed), by grid spacing; points per shortest S wavelength, the trace's misfit and the
recorded residual's, then the gradient's errors for $v_s$:

| Points per wavelength | Trace | Residual | Fresnel: all | cosine | fields | grid | Plane: all | fields | Along the Gaussian: all | fields | grid |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 3.46 | 0.96% | 1.49% | 4.15% | +0.99918 | 0.26% | 4.19% | 5.74% | 0.27% | −0.46% | +0.19% | −0.65% |
| 3.85 | 0.30% | 0.47% | 3.97% | +0.99925 | 0.11% | 4.00% | 4.97% | 0.12% | −0.42% | +0.11% | −0.53% |
| 4.62 | 0.06% | 0.09% | 2.73% | +0.99965 | 0.05% | 2.74% | 3.56% | 0.05% | −0.33% | +0.04% | −0.37% |
| 5.77 | 0.01% | 0.02% | 1.69% | +0.99987 | 0.01% | 1.69% | 2.17% | 0.01% | −0.24% | −0.01% | −0.23% |
| 6.93 | 0.01% | 0.02% | 1.20% | +0.99993 | 0.01% | 1.20% | 1.54% | 0.01% | −0.16% | +0.00% | −0.16% |
| 7.70 | 0.01% | 0.02% | 0.96% | +0.99996 | 0.01% | 0.96% | 1.26% | 0.01% | −0.12% | +0.01% | −0.13% |
| 8.66 | 0.01% | 0.02% | 0.76% | +0.99997 | 0.02% | 0.77% | 1.00% | 0.02% | −0.09% | +0.02% | −0.10% |

The wavefields' error in the gradient (*fields*) follows the trace's down to a floor of
0.01–0.02% (round-off, the layers, the 1 ms quadrature), and is smaller: a quarter of the
trace's misfit at 3.5 points per wavelength and a sixth of the recorded residual's. That is
not general: with the time error kept or with order 4 (below) the gradient is about as wrong
as the residual. Why the default's coarse-grid error weighs so little in the kernel was not
traced. The grid's sampling falls as $h^2$ (5.4 times
from 20 to 8 m, against 6.25) and dominates from the start. For $\rho$, averaged along all
three axes, the whole error is larger (11% at 3.5 points per wavelength, 1.8% at 8.7) and
*fields* about the same (0.18% and 0.02%). Cosines with the exact kernel: 0.9992 at 3.5, 0.99997 at 8.7.

*P*, the same: *fields* 0.12% (3.5 points per S wavelength, 6.0 per P), 0.12%, 0.04% (4.6),
then 0.01%; *grid* 0.00% at every spacing, because $\lambda$, which alone carries the $v_p$
kernel, sits on the node and isn't averaged; along the Gaussian −0.10% at 3.5, −0.04% at 4.6,
under 0.01% from 5.8. For $\rho$, *fields* is 0.35% at 3.5 and 0.10–0.15% from 4.6, and the
whole error falls from 6.1% to 1.2%.

*The time step* (S, 4.6 points per wavelength, order 8, optimised):

| Courant, time error | Trace | Residual | Fresnel: all | cosine | fields | grid | Plane: all | fields | Along the Gaussian: all | fields | grid |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 0.85, kept | 4.91% | 7.57% | 9.36% | +0.99952 | 8.39% | 2.74% | 9.75% | 8.39% | −7.65% | −7.31% | −0.37% |
| 0.5, kept | 1.69% | 2.61% | 4.40% | +0.99965 | 2.89% | 2.74% | 5.04% | 2.89% | −2.85% | −2.49% | −0.37% |
| 0.3, kept | 0.60% | 0.93% | 3.13% | +0.99966 | 1.02% | 2.74% | 3.92% | 1.02% | −1.24% | −0.88% | −0.37% |
| 0.85, removed | 0.06% | 0.09% | 2.73% | +0.99965 | 0.05% | 2.74% | 3.56% | 0.05% | −0.33% | +0.04% | −0.37% |
| 0.5, removed | 0.06% | 0.09% | 2.73% | +0.99965 | 0.04% | 2.74% | 3.56% | 0.05% | −0.33% | +0.04% | −0.37% |
| 0.3, removed | 0.06% | 0.09% | 2.73% | +0.99965 | 0.04% | 2.74% | 3.57% | 0.04% | −0.33% | +0.03% | −0.37% |

With leapfrog's time error kept, the gradient is wrong by 1.7 times the trace's misfit,
about as much as the recorded residual (8.4% against 7.6% at $C$ = 0.85), and $C$ = 0.3
still leaves 1.0%; removed, the error is 0.04–0.05% at every $C$. The transform
takes the time error out of the gradient as out of the traces, as expected: the transformed
traces are the time-continuous ones for any model, and the adjoint source goes back through
the transform's exact transpose (2026-11-20, "The adjoint and gradients with the new
defaults").

*Orders and coefficients* (S, 4.6 points per wavelength):

| Order, coefficients | Trace | Residual | Fresnel: all | cosine | fields | grid | Plane: all | fields | Along the Gaussian: all | fields | grid |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 4, Taylor | 11.68% | 18.00% | 15.55% | +0.99880 | 16.08% | 2.74% | 15.56% | 16.05% | +12.77% | +13.19% | −0.37% |
| 8, Taylor | 0.48% | 0.75% | 2.67% | +0.99965 | 0.43% | 2.74% | 3.52% | 0.42% | −0.03% | +0.34% | −0.37% |
| 12, Taylor | 0.05% | 0.08% | 2.73% | +0.99965 | 0.03% | 2.74% | 3.58% | 0.03% | −0.35% | +0.02% | −0.37% |
| 16, Taylor | 0.01% | 0.02% | 2.74% | +0.99965 | 0.01% | 2.74% | 3.58% | 0.02% | −0.36% | +0.01% | −0.37% |
| 4, optimised | 8.95% | 13.80% | 10.84% | +0.99912 | 11.24% | 2.74% | 10.96% | 11.23% | +8.66% | +9.06% | −0.37% |
| 8, optimised | 0.06% | 0.09% | 2.73% | +0.99965 | 0.05% | 2.74% | 3.56% | 0.05% | −0.33% | +0.04% | −0.37% |
| 12, optimised | 0.01% | 0.02% | 2.74% | +0.99965 | 0.01% | 2.74% | 3.58% | 0.02% | −0.36% | +0.00% | −0.37% |
| 16, optimised | 0.01% | 0.02% | 2.74% | +0.99965 | 0.02% | 2.74% | 3.58% | 0.02% | −0.36% | +0.00% | −0.37% |

Order 4 gets its gradient 11–16% wrong, 1.3–1.4 times its traces' misfit and a little
less than its residual's (14–18%), and along the Gaussian 9–13%; order 8 with Taylor coefficients 0.43%; from order 8 optimised up, the floor.

*The residual.* With the exact residual as the adjoint source instead of the recorded one,
*fields* falls from 0.26% to 0.12% at 3.5 points per wavelength (along the Gaussian from
+0.19% to −0.02%), and from 0.05% to 0.02% at 4.6: at the coarsest grid about half of the
gradient's error comes in with the residual, whose own error is the recorded trace's
(1.5 times the trace's misfit, the residual being about two thirds of the trace), and half
through the forward and adjoint wavefields.

**Decision.** No change to the defaults. At them, from 3.5 points per shortest S wavelength,
the solver's gradient is the wave equation's to within 0.26% (the cosine 0.9992), less than
its traces' error, and the time step doesn't matter; the gradient is as trustworthy as the
traces, so dispersion doesn't limit an inversion at the grids we use. What separates it from
the continuous kernel is how the staggered grid samples $\rho$ and $\mu$: a node's value stands
for the averages around it, which differs from a point sample by $O(h^2)$. That is the model's
parametrisation, not an error of the gradient: the forward runs use the same averages, and
differentiating the discrete run, as we do, gives the exact gradient for that
parametrisation [@sirkes1997]. Along smooth changes it costs 0.1–0.6%. A baseline test,
`the_gradient_matches_the_exact_kernels`, holds the coarsest grid's numbers (S: 0.26% and
+0.19%; P: 0.12% and −0.10%). Still to measure: interfaces and the free surface, which have
no closed-form kernels, against finer grids; and whether an inversion's model error follows.

**Reproduce:** `just gradient-accuracy` (38 minutes on four cores; `just gradient-accuracy
by_time_step` and the like for one table); the baseline with `cargo test --release --test
gradient_accuracy`.

## 2026-11-21 — A planar interface

**Question.** How accurately does the scheme reflect and transmit at an interface between
two solids, and does it matter where the interface falls between the nodes? The open
question asked to measure it against analytic coefficients and to try a band-limited model
[@mittet2017].

**Method.** Plane waves at normal incidence, where the exact answer is one-dimensional: the
particle velocity is reflected by $R = (Z_1 - Z_2)/(Z_1 + Z_2)$ and transmitted by $T = 1 + R$,
with $Z = \rho v_p$ for P and $\rho v_s$ for S, and nothing converts. A uniform plane of
sources (σzz for P, $x$ forces for S) sends them down; each side of it takes half the jump,
so a moment $m_0$ per node sends $v_z = m_0 w(t)/(2\rho v_p^2 h^2)$ and a force $f$ per node
$v_x = f w(t)/(2\rho v_s h^2)$. The grid is 25 nodes wide; the values outside its sides copy
the nearest node's every half step, so every $z$-plane stays exactly uniform and the side
layers, which act only on $x$ and $y$ derivatives, do nothing. (With ordinary edges, waves
from the sides spoilt the transmitted P wave: 5% low with the receivers 10 nodes from the
side layers, 1% at 30.) Upper medium $v_p = 2000$, $v_s = 1155$ m/s, $\rho = 2000$
kg/m³; lower 3000, 1500, 2500: $R = -0.304$ for P, $-0.238$ for S. $h = 10$ m, a Ricker
at $f_0 = 10$ Hz (P 20 and S 11.6 points per wavelength at $f_0$; S 4.6 at $2.5 f_0$), and at
$f_0 = 5$ Hz with the distances in nodes doubled; the default scheme (order 8, optimised,
$C = 0.85$, time error removed). The interface lies a fraction $\delta$ of a node below a
node. Four ways of putting the two layers on the nodes, each giving node values that the
solver then averages as always (ρ arithmetically onto the velocities, μ harmonically onto
the shear stresses):

- *node*: each node takes the layer it lies in, a node on the interface the one below
  (`[[model.layer]]` now);
- *cell*: each node takes its cell's average over $[z - h/2, z + h/2]$, density
  arithmetically and the moduli $\rho v_p^2$, $\rho v_s^2$ harmonically;
- *band*: the step band-limited to the grid's Nyquist wavenumber (a sinc tapered by a Hann
  window over ±4 nodes, integrated) and sampled, applied to density and the compliances
  $1/\rho v_p^2$, $1/\rho v_s^2$;
- *band moduli*: the same applied to the moduli themselves.

Each arrival is compared with the exact one over its window, the other arrivals' exact
values taken off: the misfit relative to the arrival, the least-squares amplitude ratio, and
the shift from the correlation's peak, in units of $h/v$ of the upper medium (a reflection's
shift is twice the interface's error in position).

**Results.** Reflected waves, $f_0 = 10 \to 5$ Hz (direct waves 0.010% and 0.026%):

| Layers | $\delta$ | P misfit | S misfit | Shift ($h/v$) |
|---|---|---|---|---|
| node | 0 | 35.1% → 17.6% | 57.0% → 29.9% | $-1.00$ |
| node | 0.25 | 17.6% → 8.8% | 30.2% → 15.2% | $+0.50$ |
| node | 0.5 | 0.72% → 0.17% | 7.5% → 1.8% | 0.00 |
| node | 0.75 | 17.6% → 8.8% | 29.4% → 15.1% | $-0.50$ |
| cell | 0, 0.25, 0.75 | 2.9–4.2% → 0.74–1.0% | 18–22% → 4.9–5.9% | $\le 0.08$ |
| band | any | 1.16–1.19% → 0.34–0.35% | 12.4–12.8% → 3.4% | $\le 0.02$ |
| band moduli | 0–0.75 | 3.8–9.0% → 1.9–4.3% | 11–16% → 4.0–6.1% | $-0.10$ to $-0.26$ |

Transmitted waves: node 5.9% (P) and 6.9% (S) at $\delta = 0$, 0.078% and 0.44% at 0.5; band
0.125% and 0.75% (→ 0.04% and 0.21%). Cell averages at $\delta = 0.5$ are the node values.

1. **Node-sampled layers put the interface midway between the last node above it and the
   first below**, wherever it lies: the shifts are $2(\frac12 - \delta)$ to within 0.01. The
   error is first order (it halves with $h/\lambda$). A layer's top on a node, as at both
   interfaces of `examples/layered.toml`, reflects $h/v$ early.
2. **Midway the error is second order** (P ×4.2, S ×4.1 per halving), an amplitude error:
   the S reflection is 6.3% weak at 11.6 points per wavelength at $f_0$, 1.5% at 23.
3. **The stencil's order doesn't matter** (`interfaces_by_order`): orders 8, 12 and 16
   give the same reflection misfits to 0.02%, at $\delta = 0$ and 0.5, node-sampled or
   band-limited, and order 4 differs by at most 0.06% for P and 1.8% for S, where its own
   dispersion shows (its direct S wave is 1.2% off). At interfaces the model's sampling
   sets the error, and longer stencils gain nothing.
4. **Averaging removes the position error but not the second-order one.** Cell averages
   leave shifts of at most 0.08 $h/v$ and larger amplitude errors than midway node sampling.
   Band-limiting makes the result independent of $\delta$ to 0.04% (P) and 0.4% (S), with
   errors between the two. Band-limiting the moduli rather than the compliances leaves a
   $\delta$-dependent position error of 0.05–0.13 $h$, as arithmetic averaging of moduli
   would: the compliances are what to band-limit.
5. **The taper** (`interfaces_by_band_limit_width`): ±2 nodes doubles the error (P 2.3–2.4%,
   S 17–18%); ±8 barely improves on ±4 (P 0.94–0.96%, S 12.5–12.6%).

Relative to the incident wave, band-limited reflections are off by 0.36% (P) and 3% (S) at
these samplings; the S reflection is the weak spot at the point densities FWI runs at.

**Decision.** `a_planar_interface_reflects_and_transmits_plane_waves` in `tests/physics.rs`
checks the interface midway (baselines above) and pins the half-node shift of a layer's top
on a node, so a change to how layers meet the nodes shows up there. Layers stay sampled at
the nodes for now: changing that changes every layered model and every baseline built on
them, and fluids need their own rule (a compliance band-limited into water makes $\mu$ zero
up to four nodes away; the Marmousi2 sections make a node fluid by majority instead).
Band-limited layers, density and compliances over ±4 nodes, are the candidate: they let an
interface lie anywhere at second-order cost. The gradient is with respect to node values,
so this changes only how a configuration's layers become a model, not the gradient. The
sinc and its taper here are ours, not checked against Mittet's paper.

**Reproduce:** `just interfaces` (3 minutes);
`just physics a_planar_interface_reflects_and_transmits_plane_waves`.

## 2026-11-21 — Band-limited layers, opt in

**Question.** The planar-interface entry found that band-limiting density and compliances
puts an interface where it lies. Can layers be built that way in general, including water
and large contrasts, and what would making it the default change?

**Method.** `[model] interfaces = "band-limited"` (`model::layer_profile`): each layer
weighs the difference of the steps at its top and bottom, and density and the compliances
$1/\rho v_p^2$, $1/\rho v_s^2$ are the weighted means. Two problems needed rules. (1) The
step's 7.3% overshoot, across a contrast $r$ in compliance, takes the stiffer side's
compliance $c$ to $c(1 - 0.073(r - 1))$: negative above $r = 14.7$ (a soft sediment on rock,
water on rock), and stiff enough to shorten $\Delta t$ well before. (2) A fluid's S
compliance is infinite, so averaging it would make $\mu$ zero four nodes into the solid.
Candidates for (1), in the study's plane-wave setup (`just interfaces`; 20 and 11.6 points
per wavelength at $f_0$, $\delta$ from 0 to 0.75): the step clamped to $[0, 1]$, and the
logarithms of the moduli band-limited instead. Then a large contrast, a sediment
($v_p = 1800$, $v_s = 400$ m/s, $\rho = 1900$) on rock (4500, 2600, 2600; 48 times the shear
modulus, $R = -0.55$ for P, $-0.80$ for S) at $f_0 = 3.5$ Hz, $\delta$ = 0, 0.25 and 0.5.
Last, `just physics` and the unit tests with the default flipped to band-limited.

**Results.**

- *Clamping* the step costs most of the gain: P reflection 2.5–6.6% (band-limited 1.2%), S
  15–24% (12.6%), no better than cell averages.
- *Logarithms* of the moduli stay positive but leave a position error, shifts of
  $-0.10$ to $-0.12$ $h/v$ for P (3.4–4.5%) and $-0.05$ to $-0.09$ for S: like moduli,
  only compliances put the interface where it lies.
- *At the large contrast* (reflection misfits; transmitted S in brackets):

  | Layers | P, $\delta$ = 0 / 0.25 / 0.5 | S, $\delta$ = 0 / 0.25 / 0.5 |
  |---|---|---|
  | node | 13.5 / 6.8 / 0.07% | 57.7 / 31.2 / 2.4% (25.7 / 14.1 / 3.3%) |
  | sinc, clamped so no modulus stiffens by more than 1.25 | 0.60 / 0.48 / 0.23% | 11.9 / 8.7 / 6.1% (11.5 / 8.5 / 6.8%) |
  | cell averages | 0.37 / 0.26 / 0.07% | 9.1 / 8.0 / 2.4% (9.3 / 7.5 / 3.3%) |

  Cell averages, which never overshoot and also keep the interface in place, beat the
  clamped sinc here; at the moderate contrast the sinc beats them (P 1.2% against
  2.9–4.2%, S 12.6% against 18–22%).
- *The rule*, then: an interface takes the sinc step unless its contrast would let the
  overshoot stiffen a modulus by more than 1.25 (`MAX_STIFFENING`: a compliance ratio above
  3.7, P and, between solids, S), and cell averages otherwise. Water: a node is fluid if the
  layer it lies in is, as with node sampling; a solid node takes the solids' S compliance
  alone, at most half its P modulus where a fluid's P compliance reaches it, so its bulk
  modulus stays positive ($\lambda \ge 0$). Through the configuration the plane-wave tests
  give the study's numbers exactly (`band_limited_interfaces_act_where_they_lie`: P 1.19%
  and 1.17%, S 12.6% and 12.8% with the interface on a node and a quarter of one off).
- *The overshoot speeds up some nodes*: 3022 m/s next to a 3000 m/s layer (2200 above),
  2179 m/s in 2000 m/s rock under water, so $\Delta t$ shrinks by 0.7–8% and
  `pml_vp_max` grows with it.
- *`just physics` with band-limited layers as the default*: the analytic tests, CPML,
  reciprocity, the dot-product test and the sphere inversion are unchanged; the long run
  drains to $2.5 \times 10^{-6}$ and $9.6 \times 10^{-7}$ (node-sampled $2.7 \times 10^{-6}$
  and $1.1 \times 10^{-6}$); the walls-and-water wavefield rebuilt backwards drifts
  $1.8 \times 10^{-6}$ ($9.6 \times 10^{-7}$). Three gradient checks fail, and in the unit
  tests the inversion's set-up test: it expects `pml_vp_max` to be the fastest layer's
  (2000, now 2179). The gradient checks perturb every node except those at the model's
  fastest speed; band-limited, the fastest is an overshoot plane (3022 m/s) and the 3000 m/s
  layer just below it is perturbed past it, which shortens $\Delta t$: the perturbed run has
  1280 samples against the observed 1270, and with water the $v_p$ check is off by 1%. Both
  models of a check have the same $\Delta t$ (checked: 253 steps at order 4, 285 at order 8,
  against 251 and 283 node-sampled), so the gradient isn't at fault; it is with respect to
  node values, which band-limiting only sets.

**Decision.** Band-limited layers are opt-in; node sampling stays the default. Making them
the default needs the gradient checks to spare nodes near the fastest speed (or pin
$\Delta t$ and `pml_vp_max`), the inversion test's expected `pml_vp_max`, and the baselines
above. Spheres are still node-sampled.

**Reproduce:** `just interfaces` (`interfaces_at_a_large_contrast` for the table);
`just physics band_limited_interfaces_act_where_they_lie`; `just unit model::`. For the
default flipped, move `#[default]` in `config::Interfaces` to `BandLimited` and run
`just physics` and `just unit`.

## 2026-11-21 — Marmousi2: what the mute removes

**Question.** Muting the slow seafloor waves stopped L2 from turning $v_s$ away below 750 m,
but left it barely moving there (2026-11-21, "Marmousi2: L2 with the slow seafloor waves
muted" and the two entries after it). How much of the start's misfit and of its gradient
does the mute take away, and does what it leaves between 1 and 1.5 km point towards the
truth? Is the wrong-way part the horizontal component's, which carries three quarters of the
misfit?

**Method** (`studies/marmousi2_study.rs`, `misfit_by_mute`). As "Where Marmousi2's misfit lies",
but split by the mute's weights $M$ instead of a hard line: for the start against the true
model's five shots, the part of the balanced L2 misfit a mute keeps,
$\tfrac12 \sum_c w_c \sum (M r)^2$ with $r = d - d_\text{obs}$, and its gradient (adjoint
source $w_c M^2 r$), each component alone. $w_c$ is the balance of the traces as recorded, so
the shares add up with the earlier entry's; the inversion balances by the muted observed
traces instead, and its gradient (a recombination of the two components') is reported too.
The part removed is the whole less the part kept. By depth band: the norm of the relative
gradient $m_0\, \partial\chi / \partial m$ and the cosine of $-\nabla$ with the true update,
raw and divided by the source-side illumination as the inversion's preconditioner divides
(water level $10^{-3}$). Six gradient runs a shot: the whole, the muted and the down-weighted
mute's kept parts, each component alone.

**Results.** The mute keeps 35.4% of the misfit ($v_x$ 29.3%, $v_z$ 6.1%), so it removes
64.6%; down-weighting to 0.1 keeps 36.5%. Norm, and cosine raw / preconditioned:

| | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m |
|---|---|---|---|---|
| $v_p$, all | $8.2 \times 10^{-3}$, +0.37 / +0.40 | $1.8 \times 10^{-3}$, +0.04 / +0.01 | $9.4 \times 10^{-4}$, −0.16 / −0.17 | $1.3 \times 10^{-4}$, +0.03 / −0.02 |
| $v_p$, kept | $6.6 \times 10^{-3}$, +0.45 / +0.46 | $1.3 \times 10^{-3}$, +0.31 / +0.30 | $3.9 \times 10^{-4}$, +0.02 / +0.01 | $6.5 \times 10^{-5}$, +0.00 / −0.03 |
| $v_p$, removed | $3.8 \times 10^{-3}$, +0.02 / +0.05 | $1.2 \times 10^{-3}$, −0.28 / −0.27 | $8.1 \times 10^{-4}$, −0.20 / −0.20 | $8.9 \times 10^{-5}$, +0.05 / −0.01 |
| $v_s$, all | $3.0 \times 10^{-2}$, +0.10 / +0.07 | $9.5 \times 10^{-3}$, −0.10 / −0.12 | $5.7 \times 10^{-3}$, −0.19 / −0.19 | $5.5 \times 10^{-4}$, −0.03 / −0.01 |
| $v_s$, kept | $1.5 \times 10^{-2}$, +0.20 / +0.17 | $1.5 \times 10^{-3}$, +0.08 / +0.04 | $5.4 \times 10^{-4}$, −0.10 / −0.07 | $6.6 \times 10^{-5}$, −0.01 / +0.01 |
| $v_s$, removed | $2.0 \times 10^{-2}$, −0.01 / −0.02 | $9.1 \times 10^{-3}$, −0.12 / −0.13 | $5.6 \times 10^{-3}$, −0.18 / −0.19 | $5.3 \times 10^{-4}$, −0.03 / −0.01 |

By component, raw cosines at 750–1000 m and 1000–1500 m:

| | $v_p$, $v_x$ | $v_p$, $v_z$ | $v_s$, $v_x$ | $v_s$, $v_z$ |
|---|---|---|---|---|
| all | −0.04, −0.21 | +0.29, +0.10 | −0.11, −0.19 | +0.02, −0.12 |
| kept | +0.24, −0.06 | +0.41, +0.19 | +0.08, −0.09 | +0.01, −0.15 |

With the inversion's own balance the kept gradient's cosines are within 0.04 of these ($v_p$
+0.44, +0.34, +0.05; $v_s$ +0.18, +0.07, −0.11 in the top three bands); its misfit at the start
is 0.338, which `muted_l2`'s first step took to 0.332. The down-weighted mute's numbers are
within 0.02 of the muted ones throughout. 3,968 s, with the parent session's CI sharing the
four cores for part of it (not a benchmark).

- *The mute removes what pointed the wrong way.* Its removed part points away from the truth
  in every band between 750 m and 1.5 km ($v_p$ −0.28 and −0.20, $v_s$ −0.12 and −0.18), as
  the split by arrival time found with a hard 400 m/s line.
- *It removes the slow waves' share of $v_s$, which is most of it below 750 m*: the kept
  $v_s$ gradient is 16% as large as the whole at 750–1000 m and 9% at 1–1.5 km, where the
  kept $v_p$ gradient is 73% and 41% as large. What is left of $v_s$ there is weakly right
  above 1 km (+0.08) and weakly wrong below (−0.10): why muted L2's $v_s$ barely moves.
- *Not only the horizontal component.* Unmuted, $v_x$ carried the wrong sign of $v_p$'s
  gradient (−0.21 at 1–1.5 km, where $v_z$'s is +0.10), and both carried $v_s$'s. Muted, the
  remaining wrong $v_s$ at 1–1.5 km is in both components ($v_x$ −0.09, $v_z$ −0.15), so it isn't
  the horizontal component, nor (muted) the slow waves; it lies in what arrives before the
  line, which this run doesn't split further (S waves and conversions faster than the line, or
  a timing error of the early arrivals from the smoothed start: not measured).
- *The preconditioner changes no cosine by more than 0.05*; it rescales, it doesn't turn.

**Decision.** The mute does what it was for: it takes out the part of the gradient that
pointed away, two thirds of the misfit with it, and leaves a gradient that points right for
$v_p$ down to 1 km. For $v_s$ below 750 m these data, muted, have little to say, and below 1 km
what they say is slightly wrong; the slow waves that carried $v_s$ there only help where they
are within half a cycle (the stages' 0.6 Hz, previous entries), which the next variant keeps.
*Tuned on this dataset:* the line (600 m/s from 0.87 s) was chosen on this part with its true
model's 300 m/s in view; the held-out entry below works it out from the start alone.

**Reproduce:** `just in marmousi2-study misfit_by_mute` (about 50 minutes on four cores
alone).

## 2026-11-21 — Marmousi2: the mute line without the truth, and a held-out part

**Question.** The maintainer's caution: "Be wary of overfitting for one dataset". The slow
waves' mute line, the stages' corners and the ranking of every variant were chosen on the
central 6 km and judged against its own true model. Which of them can be worked out from the
observed data, the start and the source instead, and what can serve as a held-out case?

**Method.** (1) *Measuring the slow waves' speed in the gathers*, observed and the start's
synthetic ones, within 1 km of each source (receivers 25 m apart; the 3.5 s records keep waves
at 300–400 m/s only to 0.8–1 km): the energy (balanced, smoothed over half a period) stacked
along lines $t = \tau + |\Delta x| / v$ for $v$ from 150 to 1000 m/s, slower than sound in
water; the same counting only after the direct wave's peak plus $0.6/f_0$ (a time the water
depth fixes); the f-k energy binned by speed $f/k$; and the loudest wavenumber of speeds
under 1000 m/s at each frequency from 0.3 to 3 Hz under a Hann taper over offset, with and
without the direct wave removed. (2) *A rule from the start and the source alone*
(`slow_waves_mute`, `mute_lines`): the line passes through $t_0$, the earliest a wave can leave
the seafloor below the source (the Ricker's peak $1.2/f_0$ less half a period, plus 425 m of
water at 1500 m/s: 0.87 s), with a taper of half a period ($0.5/f_0$ = 0.42 s), and is as fast
as needs be for the taper to end, from 500 m offset on, before waves at the start's slowest
S speed at the receivers: $1/v_\text{line} = 1/v_s - 0.42\ \text{s} / 500\ \text{m}$. (3) *A
held-out part*: the western 6 km, $x$ = 0–6 km (`convert.sh`'s `25m-west` and its start
smoothed over 250 m, `Case::part("west", …)`), with the same survey, start and numerics. Its
seafloor is the same (first solid node at 475 m, $v_s$ 345 m/s there in the truth); below it
the model differs ($v_p$ from 1028 to 4560 m/s, within the pinned time step's limit).

**Results.**

- *The measurements failed.* The stack picked 1000 m/s, the edge of the search, on every shot,
  observed and synthetic: between 300 m and 1 km the direct wave's hyperbola is close to a
  1000 m/s line. Counting only after the direct wave, the start's gathers still gave 1000 m/s
  and the observed ones 410–1000 m/s by shot; the f-k bins gave 955 m/s throughout and the
  f-k peaks 980–1000 m/s at most frequencies (the direct wave's leakage, falling with
  wavenumber, is largest at the first wavenumbers under 1000 m/s), and with the direct wave removed scattered from 320 to
  1000 m/s by shot and frequency. The direct wave and the early arrivals hold most of the
  recorded energy; the slow waves hold most of the *misfit* (they are mispredicted, the early
  arrivals aren't), not of the energy. The measuring code isn't kept.
- *The rule* gives 616 m/s on the central part (the start's slowest $v_s$ at the receivers,
  407 m/s), next to the 600 its runs used, which were chosen with the true model's 300 m/s and
  the start's 400 in view ("Where Marmousi2's misfit lies"); and 690 m/s on the western part
  (438 m/s).
- *The held-out runs were not done* before the branches were tied up: L2, muted L2 with the
  rule's 690 m/s line, and the per-stage mute, on the western part (`west_l2`,
  `west_muted_l2`, `west_stages_muted_after_the_first`). Open questions.

*What was tuned on which dataset:*

| Choice | From |
|---|---|
| the line's $t_0$ (0.87 s) and taper (0.42 s) | the source and the water's depth, not tuned |
| its speed, 600 m/s | the central part, with its true model in view; the rule gives 616 |
| full mute from 500 m offset, a half-cosine taper | by hand, on the central part |
| the stages' corners, 0.6 and 1.0 Hz | the source's spectrum (half its amplitude by 0.6 Hz) |
| which variant does best | the central part against its own true model, only |

**Decision.** Work the mute out from the start and the source (`slow_waves_mute`), and say
that the observed slow waves must also come after it, which these true models satisfy but
these runs couldn't check from the data. Until the western runs are done, every ranking in
the Marmousi2 entries holds for the central part only.

**Reproduce:** `just in marmousi2` (now also the western part's files), `just in
marmousi2-study mute_lines` (seconds).

## 2026-11-21 — An inversion with its forward wavefields rebuilt

**Question.** Rebuilding a gradient run's forward wavefield backwards from the band around
the layers (2026-11-20, "Rebuilding the forward wavefield backwards") needs less memory than
checkpoints. Can an inversion use it, keeping its memory plan exact?

**Method.** `[inversion] reconstruct = true` makes every gradient run of `Inversion::evaluate`
use `Strategy::Reconstruct` with the default segment, the length that needs least memory.
`Plan::inversion_memory` then counts the reconstruction's parts instead of the checkpoints'
(`counts_what_an_inversion_allocates`, now with the setting too), and `memory --invert`
prints the other way's peak. `rebuilding_the_wavefield_inverts_alike` inverts a small survey
both ways.

**Results.**

- The plan equals what the inversion holds with the setting, as without it.
- `examples/marmousi2/central.toml`: 2.44 GiB against 4.41 with checkpoints. The whole
  section's gradient still needs 8.19 GiB (15 with checkpoints), more than the dev
  container's 7.9.
- On the small survey the starting misfit is the same bit for bit (the forward runs are), the
  gradient differs from the replay's by $2.6 \times 10^{-6}$ of its norm, the misfit after the
  first step by $5.5 \times 10^{-6}$ of it, and $v_s$ by at most $9.4 \times 10^{-8}$.
- *Not run:* the same comparison on Marmousi2's central part over five iterations
  (`l2_rebuilt`, against `l2`'s model), where 425 m of water would drift five times more than
  rock. Open questions. (Run 2026-11-24: the models agree to about $10^{-5}$ of the update;
  "Marmousi2: an inversion with its wavefields rebuilt, against checkpoints".)

**Decision.** An option, off by default: checkpoints stay the default until an inversion of
that size has been compared both ways.

**Reproduce:** `just unit rebuilding_the_wavefield_inverts_alike`, `just unit
counts_what_an_inversion_allocates`, `just memory examples/marmousi2/central.toml --invert
--reconstruct`.

## 2026-11-21 — Marmousi2: the slow waves kept at 0.6 Hz, muted above

**Question.** Unmuted, the stages' 0.6 Hz iterations turned $v_s$ towards the truth at
750–1000 m; muted, they didn't, so it was the slow waves at frequencies low enough to be
within half a cycle that carried it (2026-11-21, "Marmousi2: the stages with the slow waves
muted"). Keep them in the 0.6 Hz stage and mute them in the later ones?

**Method** (`studies/marmousi2_study.rs`, `stages_muted_after_the_first`). The stages (below
0.6 Hz for two iterations, below 1 Hz for two, then all for one) with the slow waves' mute
(600 m/s from 0.87 s, taper 0.42 s) as a stage's own (`[[inversion.stage.mute]]`) in the
second and third stages only. Chosen, like every variant here, on this part against its own
truth (2026-11-21, "Marmousi2: the mute line without the truth, and a held-out part").

**Results.** After each stage:

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| 0.6 Hz (2) | 97.9% | $v_p$ | 0.992, +0.28 | 0.998, +0.07 | 1.015, −0.21 | 0.999, +0.05 | 1.001, −0.07 |
| | | $v_s$ | 0.970, +0.39 | 0.988, +0.16 | 1.029, −0.12 | 1.009, −0.07 | 1.000, +0.06 |
| then 1.0 Hz, muted (2) | 92.2% | $v_p$ | 0.979, +0.38 | 0.997, +0.11 | 1.017, −0.23 | 0.999, +0.05 | 1.001, −0.08 |
| | | $v_s$ | 0.949, +0.45 | 0.991, +0.14 | 1.031, −0.12 | 1.009, −0.07 | 1.000, +0.06 |
| then all, muted (1) | 91.3% | $v_p$ | 0.973, +0.41 | 0.995, +0.14 | 1.017, −0.23 | 0.999, +0.05 | 1.001, −0.08 |
| | | $v_s$ | 0.947, +0.45 | 0.991, +0.13 | 1.031, −0.12 | 1.009, −0.07 | 1.000, +0.06 |

The 0.6 Hz stage is the unmuted stages' to the last digit, as it should be. 3,608 s.

After five iterations ($v_p$ / $v_s$ error ratio):

| | L2 left | 500–750 m | 750–1000 m | 1000–1500 m |
|---|---|---|---|---|
| L2, muted | 85.7% | 0.916 / 0.970 | **0.971** / 1.004 | **0.999** / **1.001** |
| stages, unmuted | 93.2% | 0.976 / **0.946** | 1.001 / **0.987** | 1.020 / 1.044 |
| stages, muted | 89.2% | 0.972 / 0.966 | 0.995 / 1.009 | 1.003 / 1.004 |
| stages, muted after 0.6 Hz | 91.3% | 0.973 / 0.947 | 0.995 / 0.991 | 1.017 / 1.031 |

- *It keeps what the low frequencies gave $v_s$ above 1 km* (0.947 and 0.991, the unmuted
  stages' 0.946 and 0.987), which muting every stage lost (0.966 and 1.009).
- *And what they cost below 1 km.* The 0.6 Hz stage already moves $v_s$ at 1–1.5 km away
  (1.029, −0.12), the same slow waves that help above 1 km; the muted stages after it don't
  undo that (1.031), only stop it growing, where the unmuted ones went on to 1.044.
- $v_p$ follows the stages, not muted L2 (0.973, 0.995, 1.017 against 0.916, 0.971, 0.999):
  four of the five iterations are at low frequencies again.

**Decision.** No variant here recovers $v_s$ below 1 km, and each trades it against
something: muted L2 is the safest (nothing gets worse, $v_p$ improves down to 1 km), the
stages with the slow waves kept at 0.6 Hz the best for $v_s$ above 1 km at a cost of 3% below
it. These rankings come from this part and its own truth, and are untested on the held-out
part. The rest of the follow-ups were not run (open questions).

**Reproduce:** `just in marmousi2-study stages_muted_after_the_first` (60 minutes on four
cores).

## 2026-11-22 — Band-limited layers by default

**Question.** Band-limited layers put an interface where it lies (2026-11-21, "Band-limited
layers, opt in"), but flipping the default failed three gradient checks and the inversion's
set-up test. What do the checks need, and what does the flip change elsewhere?

**Method.** `config::Interfaces::BandLimited` made the default. The gradient checks
(`gradient_check` in `tests/physics.rs`) perturbed random signs at every node outside the
layers, but $v_p$ only below the model's fastest speed, which sets $\Delta t$ through the
Courant fraction and the layers' damping. Band-limited, the fastest is an overshoot plane
(3022 m/s) above a 3000 m/s layer, which a perturbation pushes past it. The checks now hold
$\Delta t$ and `pml_vp_max` at the base model's for the observed, base and perturbed runs, as
`Inversion::new` does, and perturb $v_p$ everywhere. The step was swept over
$h = 3.2 \times 10^{-2}$ to $2 \times 10^{-3}$ for $v_p$, with random signs and down the
gradient (random amounts with the gradient's signs, as the inversion's check does), under
both samplings. Then the whole of `just physics` under both samplings with the new checks;
for the misfits' checks (`inversion_gradient_check`), steps from $2 \times 10^{-2}$ to
$2.5 \times 10^{-3}$.

**Results.**

- *Random signs with $\Delta t$ held* fail: $v_p$'s extrapolated error scatters without a
  trend as $h$ shrinks, $2.5 \times 10^{-5}$ to $4.2 \times 10^{-4}$ at order 4 and
  $9.7 \times 10^{-5}$ to $7.3 \times 10^{-4}$ at order 8, and node sampling fails at
  $3.0 \times 10^{-4}$. Perturbing the fast lower layer too, which the old mask had kept
  fixed, leaves the predicted change cancelling between nodes ($4.0 \times 10^{-4}$ per unit
  $h$ against $v_s$'s $6.3 \times 10^{-3}$), and the finite differences' round-off, about
  $10^{-7}$ of a unit of misfit (the same as $v_s$'s), swamps it.
- *Down the gradient* the change can't cancel ($-4.9 \times 10^{-2}$ for $v_p$), and $v_p$'s
  extrapolated error falls as $h^4$, from $1.0 \times 10^{-4}$ at $3.2 \times 10^{-2}$ to a
  floor of about $3 \times 10^{-6}$ from $8 \times 10^{-3}$ down. At $h = 1.6 \times 10^{-2}$,
  band-limited (node-sampled):

  | | order 4 | order 8 | walls and water |
  |---|---|---|---|
  | $v_p$ | $8.5 \times 10^{-6}$ ($1.0 \times 10^{-5}$) | $2.3 \times 10^{-6}$ ($6.3 \times 10^{-6}$) | $5.4 \times 10^{-6}$ |
  | $v_s$ | $6.9 \times 10^{-5}$ ($7.1 \times 10^{-5}$) | $7.4 \times 10^{-5}$ ($7.2 \times 10^{-5}$) | $9.1 \times 10^{-6}$ |
  | $\rho$ | $2.5 \times 10^{-6}$ ($4.8 \times 10^{-6}$) | $1.2 \times 10^{-5}$ ($1.3 \times 10^{-6}$) | $5.1 \times 10^{-6}$ |

  Before, along random signs with $v_p$'s lower layer fixed (node-sampled): $v_p$
  $2.8 \times 10^{-4}$ / $3.9 \times 10^{-6}$, $v_s$ $2.1 \times 10^{-5}$ / $1.0 \times 10^{-5}$,
  $\rho$ $4.4 \times 10^{-5}$ / $1.6 \times 10^{-5}$; walls and water $6.4 \times 10^{-5}$,
  $1.2 \times 10^{-5}$, $1.6 \times 10^{-4}$. $v_s$ is now the largest, the same at both
  orders and samplings: the extrapolation's $h^4$ error along a direction that changes the
  misfit more nonlinearly, not round-off. The rebuilt wavefield's checks give the same
  numbers to $4 \times 10^{-7}$ of the predicted change.
- *Elsewhere in `just physics`*, node-sampled → band-limited: the long run drains to
  $2.7 \times 10^{-6}$ → $2.5 \times 10^{-6}$ (order 4) and $1.1 \times 10^{-6}$ →
  $9.6 \times 10^{-7}$ (order 8); the wavefield rebuilt backwards drifts $7.5$, $6.3$, $6.2$,
  $12 \times 10^{-7}$ → $8.0$, $9.0$, $8.0$, $10 \times 10^{-7}$ (orders 4 and 8, with a
  free surface and with layers all round) and $9.6 \times 10^{-7}$ → $1.8 \times 10^{-6}$ with
  walls and water; its gradient differs from the replay's by at most $7.1 \times 10^{-7}$ →
  $6.2 \times 10^{-7}$. The inversion's checks, down the gradient at one step: inversion
  gradient $4.0 \times 10^{-6}$ → $4.9 \times 10^{-6}$, filtered L2 $4.4 \times 10^{-7}$ →
  $2.4 \times 10^{-6}$, phase $4.2 \times 10^{-6}$ → $6.3 \times 10^{-7}$, filtered time
  shifts $1.3 \times 10^{-4}$ → $1.2 \times 10^{-4}$, muted filtered L2 $8.7 \times 10^{-7}$
  → $1.9 \times 10^{-5}$, windowed time shifts $2.6 \times 10^{-5}$ → $9.1 \times 10^{-5}$.
  Swept, band-limited, the muted L2 check gives $1.3 \times 10^{-4}$, $1.9 \times 10^{-5}$,
  $2.5 \times 10^{-5}$ and $5.3 \times 10^{-5}$ at $h = 2 \times 10^{-2}$, $10^{-2}$,
  $5 \times 10^{-3}$ and $2.5 \times 10^{-3}$: the extrapolation's $h^4$ error above,
  round-off growing as $1/h$ below, about equal at $10^{-2}$. Filtered L2 ($1.9 \times
  10^{-4}$, $2.4 \times 10^{-6}$, $2.3 \times 10^{-5}$, $6.2 \times 10^{-5}$) and the
  inversion gradient ($7.5 \times 10^{-5}$, $4.9 \times 10^{-6}$, $5.7 \times 10^{-7}$,
  $1.4 \times 10^{-5}$) behave the same. A wrong gradient would leave the same error at every
  step, so these moved within the checks' noise; node sampling's $8.7 \times 10^{-7}$ was a
  lucky cancellation in it. Every other test is unchanged (its configuration sets the
  sampling, or has no interface between layers).
- The inversion's set-up test expected `pml_vp_max` to be the rock's 2000 m/s; the start's
  fastest node is now the overshoot beside the water, which it now takes.

**Decision.** Band-limited layers are the default; `interfaces = "nodes"` keeps node
sampling. The gradient checks hold $\Delta t$ and the layers' damping and go down the
gradient, and their tolerance is tightened from $3 \times 10^{-4}$ to $1.5 \times 10^{-4}$,
twice the largest error. The doubled drift of the wavefield rebuilt beside water is recorded,
not traced: band-limiting puts solid nodes with small shear moduli beside the water, a
candidate (the gradient's notes on $\mu \ll \lambda$), untested.

**Reproduce:** `just physics`; for node sampling, move `#[default]` in `config::Interfaces`
back to `Nodes`. The step sweeps need a loop over $h$ in `gradient_check` and
`inversion_gradient_check` (not committed).

## 2026-11-22 — The free surface against Lamb's problem

**Question.** The P-doubling test's 2.5% is mostly its reference (2026-11-20, "The free
surface on finer grids"), which leaves the free surface's own accuracy unmeasured. How
accurate is it for the wave it exists for, the Rayleigh wave, and is the error the free
surface's or the stencil's?

**Method.** Lamb's problem for a Poisson solid: Pekeris's closed form for the vertical
displacement of the surface under a vertical step force on it [@pekeris1955], his eqs.
45–48 (read from the article's scanned pages; `tests/common/lamb.rs`). With
$\tau = \beta t/r$ and $\gamma^2 = (3 + \sqrt3)/4$, the Rayleigh pole, a downward force $F$
moves the surface down by $w = 0$ for $\tau < 1/\sqrt3$;
$$
w = \frac{F}{32\pi\mu r}\left[6 - \frac{\sqrt3}{\sqrt{\tau^2 - \frac14}}
  - \frac{\sqrt{3\sqrt3 + 5}}{\sqrt{\gamma^2 - \tau^2}}
  + \frac{\sqrt{3\sqrt3 - 5}}{\sqrt{\tau^2 - \frac{3 - \sqrt3}{4}}}\right]
$$
for $1/\sqrt3 < \tau < 1$; $w = \frac{F}{16\pi\mu r}\left[6 - \sqrt{3\sqrt3 + 5}/\sqrt{\gamma^2 -
\tau^2}\right]$ for $1 < \tau < \gamma$; and Boussinesq's $3F/(8\pi\mu r)$ after. The
bracket vanishes exactly at the P arrival, both sides at $\tau = 1$ are $(1 - \sqrt3)/8$, the
forms agree with his integrals (eqs. 33–44), and the static value is Boussinesq's for
$\nu = \frac14$: a wrong coefficient breaks one of these. For the solver's Ricker force the
velocity is $w * s''$: Simpson's rule after $t' = t_P + u^2$ and $t' = t_R - u^2$, which
removes the Rayleigh singularity, plus the static part's exact term; 2000 and 4000 intervals
agree to $7 \times 10^{-12}$ of the peak (`lambs_reference_is_consistent`). The survey: $v_p$
3000 m/s, $v_s = v_p/\sqrt3$, $\rho$ 2500 kg/m³; a downward force at 15 Hz on the surface;
$v_z$ on the surface at 150, 240 and 330 m along $x$ and 254.6 m on the diagonal; the
Rayleigh wave ($0.9194\,v_s$) 106 m long at $f_0$, 10.6 points at $h = 10$ m, where the
shortest S wavelength has the default's 4.6. Spacings 10 to 2.5 m at order 8; order 16 and
the time error kept ($C = 0.3$) at 10 and 5 m. Per receiver: the L2 misfit, the amplitude
$\langle v, w\rangle/\langle w, w\rangle$, the largest swing's lateness and its size.

**Results** (order 8; the four receivers' range, or 150 / 240 / 330 m):

| $h$ (m) | misfit | swing's size | lateness (samples) | Rayleigh speed |
|---|---|---|---|---|
| 10 | 15.5 / 21.4 / 28.2% (diagonal 22.5%) | +4.8–5.0% | −1.00 / −1.44 / −1.90 | +0.99% |
| 7.5 | 10.5 / 13.9 / 18.1% | +5.6–5.8% | −0.81 / −1.18 / −1.56 | +0.62% |
| 5 | 6.4 / 7.8 / 9.5% | +5.2–5.4% | −0.57 / −0.83 / −1.11 | +0.30% |
| 3.75 | 4.8 / 5.4 / 6.3% | +4.4–4.5% | −0.42 / −0.62 / −0.84 | +0.17% |
| 2.5 | 3.3 / 3.5 / 3.8% | +3.3% | −0.27 / −0.40 / −0.55 | +0.077% |

The speed comes from the lateness's growth with distance and the sample interval (1.2465 ms
at 10 m, in proportion to $h$). Order 16 is within 1 point of order 8 (15.1 / 20.7 / 27.2% at
10 m, 6.3 / 7.6 / 9.3% at 5 m), and with the time error kept the misfits are within 0.6 point
and the lateness, in time, the same.

- *The free surface, not the stencil, sets the error.* The stencil's order and the time
  error change nothing; at the default's 4.6 points per shortest S wavelength, where the
  interior's S-wave error is about 1% after ten wavelengths, the Rayleigh wave misfits by
  15–28% within three of its own.
- *Two errors.* The Rayleigh wave runs fast, 0.99% at 10 m, falling as $h^{1.8}$ over the
  range: second order, the misfit's part that grows with distance. And its largest swing is
  3–6% too large at every distance, falling only to 3.3% at 2.5 m: first order at the fine
  end (4.4% at 3.75 m, 3.3% at 2.5 m), and at the coarse end below that trend, where the
  phase error also lowers the peak.
- *A candidate for the second, not tested:* the free surface mirrors $v_z$ evenly, so $v_z$
  continued above the surface has a kink, and interpolating across it reads $v_z(0) + c\,h\,
  \partial_z v_z$ with $c = 0.342$ at order 8 (0.375 at 4, 0.329 at 16: hardly the order's,
  as measured). A Rayleigh wave's $\partial_z w / w$ at the surface is $0.227k$ for
  $\nu = \frac14$, so a receiver over-reads by $0.078\,kh$ and the surface force, its
  transpose, over-excites by as much: 2.3% at 5 m and 1.2% at 2.5 m together at $f_0$,
  against 5.2% and 3.3% measured. It accounts for part of it, falling at the same rate.

**Decision.** The free surface is the solver's largest error for surface waves, by far: a
Rayleigh wave needs about 40 points per wavelength at $f_0$ for a few per cent, where body
waves need 4.5 at the shortest. `a_force_on_the_free_surface_matches_lambs_problem` pins
the 10 m numbers (limits just above them). A higher-order free surface [@mittet2002;
@kristek2002] or summation-by-parts closures [@oreilly2017] would address the speed; the
swing's size may be the surface's sampling of $v_z$ (the candidate above), which a free
surface with $v_z$ on the surface plane would also answer. Surface data, Marmousi2's
included, carry this error into the misfit.

**Reproduce:** `just physics lamb`; `just accuracy lambs_problem_on_finer_grids` (about two
and a half minutes).

## 2026-11-22 — Sources and receivers between nodes

**Question.** Sources and receivers snapped to the nearest node, and a receiver 0.4 of a node
off its position cost 26% misfit at 3.9 points per wavelength (2026-11-20, removing time
dispersion). Can they sit where they are, with the scheme's accuracy and the adjoint's
exactness intact?

**Method.** A position becomes grid coordinates, position over spacing, whole numbers on a
node (within $10^{-9}$, so a configuration on nodes reads exactly as before). Each component
lives on a lattice, nodes or half nodes along each axis (`Field::lattice`), and is read at a
point from the $2L$ values of its lattice around it along every axis the point lies off: on
its own lattice point, the value; a staggered value onto a node, the stencil's interpolation as
before; otherwise weights for an offset $\delta \in (0, 1)$ past the value below
(`Stencil::interpolation_at`). With Taylor's coefficients those are Lagrange's; with optimised
ones they minimise the largest complex error $|\sum_j w_j e^{i x (j - \delta)} - 1|$ for
$kh$ up to the stencil's band, weighted by $(k/k_\text{band})^{-2}$ as the node's are, exact
for constants and linear functions (Lagrange's weights plus a null-space combination, Lawson's
algorithm on the modulus). The three axes multiply (`Solver::field_weights`); along $z$, values
above a free surface fold onto their mirror images with the field's parity, odd for $\sigma_{zz}$,
$\sigma_{xz}$ and $\sigma_{yz}$. A source spreads with the same weights, so it stays the
receiver's transpose; Hicks (2002) does the same with Kaiser-windowed sincs [@hicks2002].
Pressure's adjoint
source applies the node's stiffness (plane stress on the surface) to the three normal weights,
and the gradient's pressure residuals go to the adjoint strain with them. Checked against
Stokes's solution, reciprocity, the dot-product test and a gradient check, each with the
source and receivers between nodes, some between the free surface and the first node.

**Results.**

- *Weights.* The design at $\delta = \frac12$ reproduces the node's to $10^{-13}$ (order 4 to
  16). Largest error over the band, Lagrange → optimised: order 4 (band 1.5) $3.3 \times
  10^{-2}$ → $2.0 \times 10^{-2}$ at $\delta = 0.1$, $9.1 \times 10^{-2}$ → $5.7 \times 10^{-2}$ at
  0.37; order 8 (1.8) $1.8 \times 10^{-2}$ → $1.6 \times 10^{-3}$, $5.1 \times 10^{-2}$ →
  $4.7 \times 10^{-3}$; order 16 (2.4) $4.4 \times 10^{-2}$ → $7.2 \times 10^{-4}$,
  $1.3 \times 10^{-1}$ → $2.1 \times 10^{-3}$. Minimising the real and imaginary parts
  separately came out $7 \times 10^{-2}$ away from the node's design at $\delta = \frac12$: part by
  part the optimum isn't unique, and the design picked a needless phase error.
- *Accuracy.* A force at (40.37, 39.62, 40.89) nodes and receivers the same offsets from it
  (6.9 points per S wavelength): 0.001–0.007% against Stokes's solution, as on the nodes
  (0.001–0.005%). With the force on a node and receivers 0.37–0.41 of a node off, snapped:
  10.0%, 17.7%, 7.7% ($v_x$) and 0.14% ($v_y$); exact: 0.003%, 0.005%, 0.007% and 0.001%.
- *Transposes.* Reciprocity, one end on the surface between nodes or 4.1 m below it (between
  the surface and the first node): $\le 6.8 \times 10^{-7}$ at orders 4 and 8, as on the nodes
  ($\le 7.9 \times 10^{-7}$). The dot-product test with every receiver and the source moved by
  (3.7, −2.4, 4.1) m, all four components: $3.8 \times 10^{-10}$ (rigid walls) and
  $5.9 \times 10^{-8}$ (absorbing layers). The first version gave pressure's adjoint the row
  sums of the stiffness, right only where the three normal weights are equal; moved along $z$
  only, pressure broke the test ($2.7 \times 10^{-3}$, $2.1 \times 10^{-2}$), moved sideways it
  didn't ($1.8 \times 10^{-8}$). The gradient check with the gradient model moved by
  (−3.7, −2.4, 4.1) m, pressure recorded 4.1 m below the surface: $v_p$ $2.4 \times 10^{-7}$,
  $v_s$ $7.3 \times 10^{-5}$, $\rho$ $1.1 \times 10^{-5}$, as on the nodes.
- *The existing tests.* Lines whose receivers fell between nodes (and three sources) moved
  them: the sphere inversion left 18.2% of its misfit instead of 17.9%, and the misfits'
  check failed for the time shifts ($6.2 \times 10^{-3}$, $3.9$–$5.4 \times 10^{-3}$ for $h$
  from $2 \times 10^{-3}$ to $1.25 \times 10^{-4}$). One-sided differences show why: forward
  and backward slopes differ by about 1% as $h \to 0$, so one trace's correlation peak changes
  lag at the start itself, where the shift has a kink; filtered L2's errors stay symmetric
  ($\pm 1.8 \times 10^{-2}$ at $1.25 \times 10^{-4}$). The tests now list the positions they
  used to snap to, and every number is as before.

**Decision.** Sources and receivers sit where they are; there is no option to snap. On nodes
nothing changes. A point between nodes reads $(2L)^3$ values (512 at order 8), which costs
nothing next to a step.

**Reproduce:** `just unit fd::tests::interpolates_from_any_offset`; `just physics between`
(the force, reciprocity, dot-product and gradient checks between nodes).

## 2026-11-23 — Marmousi2: the held-out western part

**Question.** Every Marmousi2 ranking so far came from the central 6 km, judged against its
own truth (2026-11-21, "Marmousi2: the mute line without the truth, and a held-out part").
Do the rankings hold on the western 6 km, which none of the choices saw?

**Method** (`studies/marmousi2_study.rs`: `west_l2`, `west_muted_l2`,
`west_stages_muted_after_the_first`, `seafloor_speeds`, `west_misfit_by_mute`). The same
survey, start (smoothed over 250 m) and numerics on $x$ = 0–6 km (`Case::part("west", …)`),
three of the central part's variants:
- L2 for five iterations;
- L2 with the slow waves muted, before the line that `slow_waves_mute` works out from the
  west's own start (690 m/s from 0.87 s, taper 0.42 s);
- the stages with that mute from the second stage on.

The central part's runs used 600 m/s, chosen with its truth in view; the rule gives 616 there.
Every source and receiver lies on a node and the models are files, not layers, so the
defaults changed since those runs (band-limited layers, exact positions) don't apply.
Two diagnostics followed:
- `seafloor_speeds`, which uses the truth, compares the start's S speeds under the seafloor
  with the truth's in both parts.
- `west_misfit_by_mute` splits the west's starting misfit and gradient by its mute, as
  "Marmousi2: what the mute removes" did on the central part.

The inversions ran in the dev container with 8 CPUs, and the split ran natively on the Mac
(`just mac-test`).

**Results.** After five iterations, error ratio and cosine with the true update on the
western part:

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| L2 | 17.3% | $v_p$ | 1.227, +0.05 | 0.988, +0.26 | 0.986, +0.19 | 0.999, +0.06 | 1.004, −0.33 |
| | | $v_s$ | 0.714, +0.70 | 1.018, +0.31 | 0.935, +0.36 | 1.000, +0.05 | 0.998, +0.28 |
| L2, muted | 41.3% | $v_p$ | 1.167, +0.13 | 1.055, +0.20 | 1.013, +0.17 | 0.997, +0.10 | 1.001, −0.20 |
| | | $v_s$ | 0.791, +0.61 | 0.978, +0.26 | 0.999, +0.04 | 1.001, −0.17 | 0.999, +0.29 |
| stages, muted after 0.6 Hz | 64.0% | $v_p$ | 1.006, +0.09 | 0.987, +0.24 | 0.992, +0.25 | 1.000, +0.01 | 1.003, −0.39 |
| | | $v_s$ | 0.911, +0.48 | 0.993, +0.13 | 0.983, +0.18 | 1.000, +0.06 | 0.998, +0.38 |

Next to the central part ($v_p$ / $v_s$ error ratio):

| | part | L2 left | 500–750 m | 750–1000 m | 1000–1500 m |
|---|---|---|---|---|---|
| L2 | central | 57.9% | 0.900 / 0.973 | 0.994 / 1.095 | 1.020 / 1.070 |
| | west | 17.3% | 1.227 / 0.714 | 0.988 / 1.018 | 0.986 / 0.935 |
| L2, muted | central | 85.7% | 0.916 / 0.970 | 0.971 / 1.004 | 0.999 / 1.001 |
| | west | 41.3% | 1.167 / 0.791 | 1.055 / 0.978 | 1.013 / 0.999 |
| stages, muted after 0.6 Hz | central | 91.3% | 0.973 / 0.947 | 0.995 / 0.991 | 1.017 / 1.031 |
| | west | 64.0% | 1.006 / 0.911 | 0.987 / 0.993 | 0.992 / 0.983 |

The west's balanced L2 misfit at the start is 0.234, against the central part's 0.660. The
three runs took 2,027, 2,095 and 2,676 s; the central ones took 2,634, 2,769 and 3,608 s on
4 CPUs.

Under the seafloor (`seafloor_speeds`):

| | $v_s$ at 475 m, true / start | 250 m below, harmonic mean, true / start | delay over 1 km, mean (largest) |
|---|---|---|---|
| central | 345 / 407–684 m/s | 414 / 490 m/s | 0.37 s (0.80) |
| west | 345 / 438–448 m/s | 431 / 448 m/s | 0.09 s (0.13) |

Half a period of the 1.2 Hz Ricker is 0.42 s.

- *The central ranking doesn't hold.*
  - In the west, L2 alone recovers $v_s$ best at every depth down to 1.5 km (0.714 with a
    cosine of +0.70 at the top, 0.935 with +0.36 at 1–1.5 km). In the centre it was the one
    variant that turned $v_s$ away below 750 m.
  - Muted L2, the centre's safest, makes $v_p$ worse in the west: 1.167 at 500–750 m and 1.055
    at 750–1000 m.
  - The stages muted after 0.6 Hz are the only variant that makes nothing worse in the west:
    the worst is $v_p$'s 1.006 at the top. In the centre they made $v_s$ worse at 1–1.5 km
    (1.031).
  - No variant is best, or harmless, on both parts.
- *Why: in the west the start predicts the slow waves within half a cycle.*
  - There the start's $v_s$ in the 250 m under the seafloor is within 4% of the truth's.
    Waves at the truth's speeds fall 0.09 s behind the start's over 1 km, and 0.13 s at most.
  - In the centre the start is 18% fast. Smoothing over 250 m has mixed faster rock into the
    soft sediments: the start has 407–684 m/s where the truth has 345 m/s all along the
    seafloor. There the slow waves fall 0.37 s behind per km, and up to 0.80 s, so they pass
    half a cycle within about a kilometre.
  - The slow waves are the same kind of data in both parts. Within half a cycle (the west,
    and the centre's 0.6 Hz stage) their gradient points towards the truth; beyond it (the
    centre at full band) it points away.
- *The split agrees* (`west_misfit_by_mute`). The mute removes about as much of the west's
  misfit as of the centre's (73.7% against 64.6%), but what it removes points the other way.
  Raw cosines with the true update, west / central (the centre's from "Marmousi2: what the
  mute removes"):

  | | 500–750 m | 750–1000 m | 1000–1500 m |
  |---|---|---|---|
  | $v_p$, removed | +0.05 / +0.02 | +0.12 / −0.28 | −0.02 / −0.20 |
  | $v_s$, removed | +0.58 / −0.01 | +0.00 / −0.12 | +0.24 / −0.18 |
  | $v_p$, kept | +0.13 / +0.45 | +0.32 / +0.31 | +0.14 / +0.02 |
  | $v_s$, kept | +0.48 / +0.20 | −0.20 / +0.08 | +0.04 / −0.10 |

  - *The removed part holds almost all of $v_s$'s gradient below 750 m*, as in the centre:
    the kept part is 8% as large at 750–1000 m and 3% at 1–1.5 km. That is why muted $v_s$
    barely moves there (0.978, 0.999).
  - *What the mute keeps points away at 750–1000 m* ($-0.20$).
  - *$v_p$'s whole gradient at 500–750 m is only weakly aligned* (+0.09, against the centre's
    +0.37), so the L2 runs' $v_p$ there drifts away over the iterations rather than starting
    off wrong.
  - $v_x$ carries 94.4% of the west's misfit.
  - The run took 1,060 s natively on the Mac, with the container's CI sharing the cores for
    part of it, so it isn't a benchmark.
- *Fitting more of the data recovers more here.* L2 leaves 17.3% of the west's misfit and
  is its best variant for $v_s$. The central part's "L2 fits the most data and recovers the
  least" held only for that part.
- *$v_p$ at 500–750 m moves away in both L2 runs*, with cosines near zero (+0.05, +0.13): its
  update there is mostly not the true one. The stages, at low frequencies for four of their
  five iterations, leave it alone (1.006).

**Decision.** Whether to mute the slow waves depends on whether the start predicts them
within half a cycle, and the mute rule doesn't ask that. `slow_waves_mute` places the line
ahead of the start's slowest S waves, which is the same in both parts. So no mute becomes a
default, and no ranking from either part is general.

What the decision needs is a test, from the data, of whether the slow waves are
cycle-skipped. One option is the lag between observed and synthetic traces after the line,
offset by offset, measured once at each stage's start and held through the stage, so that
the misfit stays smooth within it. A better shallow start would make the test pass more often.
Neither is written.

The whole-section inversion (`examples/marmousi2/whole.toml`) mutes at 600 m/s throughout.
It covers both parts, so its result should be judged region by region, not only by depth.

**Reproduce:** `just in marmousi2-study west_l2`, `west_muted_l2` and
`west_stages_muted_after_the_first` (35–45 minutes each on 8 CPUs), `seafloor_speeds`
(seconds), `west_misfit_by_mute` (18 minutes natively on the Mac); or natively, `just in mac-test
marmousi2_study`, then `out/mac/marmousi2_study <name> --ignored --exact --nocapture`.

## 2026-11-23 — Marmousi2 in the literature

**Question.** Which published inversions of Marmousi2 [@martin2006] can ours be set
against, how do their setups differ from ours, and which comparison is worth making first?

**Method.** The paper library, web searches and Crossref; the full texts that could be
opened were read (three in the library, three as the publishers' or arXiv's HTML by reading
agents), the rest as abstracts. `docs/marmousi2-literature.md` has the table, the notes on
each study and the proposed comparisons; every work is in the bibliography with how deeply
it was read. Proposed configurations were sized with `vibe-rations memory --invert` (the
macOS build; the 20 m surveys on a stand-in layered model with $\Delta t$ and `pml_vp_max`
pinned, which fixes the plan). The effect of the literature's model change on ours was
measured on `convert.sh`'s files: $v_s$ raised to $v_p/\sqrt3$ wherever it is lower on a
solid node, i.e. Poisson's ratio capped at 0.25.

**Results.**

- *The elastic Marmousi2 inversions read in full raised $v_s$ first*: Poisson's ratio
  capped at 0.25 [@kohn2012], set to 0.25 with the water removed [@jeong2012], set to about
  0.25 [@cao2022]; another runs 20 Hz on a 20 m grid, where the original sediments would get
  under a point per S wavelength, and doesn't say [@sun2022]. None found says it keeps the
  soft sediments. The cap changes $v_s$ at 94.7% of the central part's solid nodes (90.7% of
  the whole section's), by 131%, 98%, 59%, 26% and 9% on average in the bands 475–750,
  750–1000, 1000–1500, 1500–2500 and 2500–3500 m; the slowest $v_s$ goes from 315 to
  886 m/s (start: 407 to 953; western part: 345 to 599; whole section: 303 to 599, set by
  nodes with $v_p$ near 1040 m/s). The capped model has no slow seafloor waves.
- *They invert 8–20 Hz from 6–10 Hz sources on 20 m grids*, lowest bands from 0.2 Hz
  [@jeong2012], 0–5 Hz [@cao2022], up to 2 Hz [@kohn2012], 2–4 Hz [@sun2022], 3–5 Hz
  [@pan2018]; for 40–1300 iterations, from starts as smooth as ours or smoother (Gaussian
  800 m [@kohn2012], a linear gradient [@jeong2012]).
- *One reports our measure*: $E_p = \lVert m_p^\text{est} - m_p^\text{true} \rVert /
  \lVert m_p^0 - m_p^\text{true} \rVert$ was 0.83, 0.72 and 1.04 for $v_p$, $v_s$ and $\rho$
  after 40 L-BFGS iterations at 3–8 Hz on a 3.4 × 1.2 km section with surface acquisition
  [@pan2018]. Cao et al. report relative data residuals of 2.25–2.86% [@cao2022]; the rest,
  pictures. None reports a cosine with the true update or anything by depth.
- *Soft seabeds*: on a Valhall synthetic elastic inversion needed low frequencies, a
  hierarchy of parameters and components [@brossier2009b] and, with noise, $\ell_1$
  [@brossier2010]; ocean-bottom field studies stage $v_p$ from $v_z$ before $v_s$ from PS
  waves [@sears2008; @sears2010], or mute the Scholte waves [@warner2013; @prieux2013b];
  surface waves are tapered out [@yuan2014], fitted by envelope first [@yuan2015], or
  stripped by offset and frequency [@masoni2016].
- *Memory of the proposed comparisons*: our survey on the capped model is `central.toml`'s
  grid and pins, 4.41 GiB (2.44 rebuilt); Köhn et al.'s streamer survey at 20 m ($535
  \times 41 \times 175$ nodes, 3,750 steps, 100 shots) 19 GiB (11 rebuilt), Sun & Demanet's
  ocean-bottom one (50 shots) 18 GiB (10 rebuilt), about 11 minutes per shot and iteration
  on four cores; the whole section 48 GiB (22 rebuilt).

**Decision.** The published elastic Marmousi2 successes are on a model with roughly
doubled shallow $v_s$ and no slow seafloor waves, at frequencies ten times ours, so they
are not yet comparable with our results. First comparison: our central and western parts
with the cap applied to truth and start (start capped before smoothing), everything else
as `central.toml`: five L2 iterations, with and without the mute, error ratio and cosine by
band. If $v_s$ then moves towards the truth below 750 m, the soft seabed is what separates
us from the literature, and the soft-seabed studies above say what to try next; if not,
the band or the iterations do. It needs a cap in `extrude` (applied to the fine samples
before averaging) or a script; no solver change. Then the literature's band on our survey
(the capped model holds about 7.9 Hz at 25 m), Pan et al.'s $E_p$ over all free nodes at
5–40 iterations, and Cao et al.'s residual measure on `whole.toml`'s results. Nothing was
run; this commit changes only `docs/`.

*Revised after the held-out part* (previous entry). The note's "Keep or mute the slow
waves" now puts a check from the data first, and this control second. The check is the
phase of the slow waves against the start's synthetics, offset by offset at 0.6 and
1.2 Hz [@fichtner2011; @shah2012], the latter read as an abstract only. It needs only
forward runs, about 80 s per part. The mute then goes beyond the offset where that phase
stops being continuous.

**Reproduce:** the cap's effect, in numpy (run here with a plain-Python `.npy` reader, the
host having no numpy): `vs_hard = np.where(vs > 0, np.maximum(vs, vp / np.sqrt(3)), 0)` on
`examples/marmousi2/25m-central/{vp,vs}.npy` and the others, then the share of solid nodes
changed and the mean of `vs_hard / vs - 1` by depth band (row × 25 m). The memory:
`vibe-rations memory <config> --invert` on the configurations the note describes.

## 2026-11-23 — The free surface's amplitude excess is the mirrored $v_z$'s kink

**Question.** Lamb's problem found the Rayleigh wave's largest swing 3–6% too large and left
a hypothesis untested (2026-11-22, "The free surface against Lamb's problem"): the free
surface mirrors $v_z$ evenly, so $v_z$ continued above the surface has a kink, and
interpolating $v_z$ onto the surface reads it as if from $c\,h$ below, $c = 0.340$ at order 8
(the mean depth of a surface receiver's weights over $h$, from the solver's own operator). A
surface force, the receiver's transpose, acts from the same depth. A Rayleigh wave's $v_z$
grows with depth at the surface, $\partial_z w / w = 0.227\,k$ for $\nu = \frac14$, so each end
should over-read by about $0.227\,k\,c\,h$: in proportion to frequency at a fixed $h$. And
$v_z$ itself lives at $h/2$, so a source and receivers there, which interpolate nothing along
$z$, should show none of it. (The earlier entry's "2.3% at 5 m together" is that estimate for
one end; both together are 4.6%.)

**Method.** Lamb's survey (`tests/common/lamb.rs`) at a fixed $h = 5$ m and $f_0$ = 7.5, 10, 15,
20 and 30 Hz ($kh$ = 0.15–0.59 for the Rayleigh wave at $f_0$): (a) source and receivers on the
surface, as before; (b) the source on the surface, the receivers at $h/2$; (c) both at $h/2$,
where the exact positions (2026-11-22, "Sources and receivers between nodes") put them on
$v_z$'s own points. The exact answers at $h/2$ are Pekeris's surface traces taken down by the
Rayleigh wave's depth dependence, $(q\,e^{-qkz} - a\,e^{-skz})/(q - a)$ with $q = 0.8475$,
$s = 0.3933$, $a = 2q/(1 + s^2)$, once per end at $h/2$, frequency by frequency: exact for the
Rayleigh wave, which carries the swing, an approximation for the much weaker body waves. Each
end's own excess comes from pairs of runs that differ in that end alone, receiver by receiver:
the receiver's (a) − (b), the source's (b) − (c), so whatever else the free surface gets wrong
cancels. Measured: the largest swing's size and the amplitude $\langle v, e\rangle/\langle e, e
\rangle$ against the exact answer $e$ (`the_free_surface_excess_by_frequency_and_depth` in
`studies/accuracy.rs`).

**Results.** The largest swing's excess (the four receivers' range):

| $f_0$ (Hz) | $kh_R$ | (a) both on the surface | (b) receivers at $h/2$ | (c) both at $h/2$ |
|---|---|---|---|---|
| 7.5 | 0.148 | +3.2 to +4.0% | +1.5 to +2.5% | −0.2 to +0.9% |
| 10 | 0.197 | +4.0 to +4.8% | +1.8 to +2.7% | −0.5 to +0.6% |
| 15 | 0.296 | +5.2 to +5.4% | +1.9 to +2.1% | −1.3 to −1.1% |
| 20 | 0.395 | +5.6 to +6.3% | +1.4 to +2.1% | −2.6 to −1.9% |
| 30 | 0.592 | +4.9 to +6.1% | −0.6 to +0.6% | −5.7 to −4.6% |

Each end's own excess, the same at every receiver to within 0.2 point:

| $f_0$ (Hz) | receiver's end | source's end | per unit $kh_R$ | $0.227\,c\,kh_R$ at $f_0$ |
|---|---|---|---|---|
| 7.5 | +1.55 to +1.71% | +1.54 to +1.68% | 11.1 / 11.0% | 1.15% |
| 10 | +2.12 to +2.26% | +2.08 to +2.21% | 11.3 / 11.0% | 1.53% |
| 15 | +3.27 to +3.29% | +3.17 to +3.19% | 11.1 / 10.8% | 2.29% |
| 20 | +4.17 to +4.20% | +4.01 to +4.04% | 10.6 / 10.2% | 3.04% |
| 30 | +5.44 to +5.49% | +5.15 to +5.20% | 9.3 / 8.8% | 4.52% |

The amplitude measure gives about half a point less per unit $kh_R$ (10.2–10.8% to
20 Hz, 7.8–8.2% at 30 Hz).

- *The hypothesis holds.* Each end on the surface over-reads by the same amount, source and
  receiver alike as reciprocity requires, in proportion to frequency at a fixed $h$: about
  11% per unit $kh_R$, flat to $kh_R = 0.4$ and slightly less at 0.6. With both ends at $h/2$
  the excess is gone at low frequency (+0.4% and +0.1% at 7.5 and 10 Hz, within the body
  waves' approximation). At 15 Hz and 5 m the two ends make +6.5% of Lamb's +5.3%.
- *Its size is about 1.45 times the first-order estimate at $f_0$ up to 20 Hz* (1.2 at
  30 Hz), as if the swing were read at about $1.45 f_0$. That is plausible, since the swing of
  a velocity trace weighs frequencies above $f_0$, but not traced.
- *What is left is another error, negative and growing about as $f^2$:* in (c) $-1.2$%,
  $-2.3$% and $-5.2$% at 15, 20 and 30 Hz. With the kink's excess it partly cancels, which is
  why the total in (a) stopped growing with frequency and why Lamb's excess looked smaller
  than first order at the coarse end. From 15 Hz up, the misfit in (c) is within 1.5 points of
  (a)'s (5.0–8.5% against 6.4–9.5% at 15 Hz): there the Rayleigh wave's speed error, not the
  kink, sets it. At 7.5 and 10 Hz the kink is half the misfit (1.0–1.6% in (c) against
  3.2–3.8% in (a)).

**Decision.** The amplitude excess is not a propagation error: it is how sources and
receivers on the surface read and act on $v_z$ across the even mirror. A better free surface
has two separate things to fix. (1) The surface's sampling of $v_z$: continue $v_z$ above the
surface with the slope the boundary condition gives, $\partial_z v_z =
-\frac{\lambda}{\lambda + 2\mu}(\partial_x v_x + \partial_y v_y)$ from $\sigma_{zz} = 0$,
either in the point operators alone (read $v_z(0) \approx v_z(h/2) - \frac h2\,\partial_z v_z$,
a linear functional whose transpose is the source, so the adjoint stays exact), or in the
mirror itself (the image method, which must then pass the reciprocity and long-run tests).
The point operators are the smaller change and would remove an error of 11% per unit $kh_R$
per end. (2) The Rayleigh wave's speed, about 1% fast at 10 m (second order), and the smaller
negative amplitude error of case (c), which a free surface of higher order must address
[@mittet2002; @kristek2002; @oreilly2017].

**Reproduce:** `just accuracy the_free_surface_excess_by_frequency_and_depth` (about four
minutes on four cores).

## 2026-11-23 — Continuing the mirrored fields with their slope

**Question.** The free surface's amplitude excess is the evenly mirrored $v_z$'s kink, read
by sources and receivers on the surface (the entry before). Can the point operators read
across the surface without it, keeping sources the receivers' transpose and the gradient
exact?

**Method.** Where an interpolation along $z$ folds values from above the surface onto their
mirror images with even parity (velocities, $\sigma_{xx}$, $\sigma_{yy}$, $\sigma_{xy}$),
continue the field with its slope instead of flat: $v(-\zeta) = v(\zeta) - 2\zeta\,\partial_z
v(0)$ to second order, so each folded weight $w$ adds $-2w\zeta$ times the slope, estimated
one-sidedly from the field's first values below (Lagrange's derivative at the surface;
`Solver::continue_with_slope`). Odd fields vanish on the surface and keep their fold. The
operator is linear in the fields and independent of the model, so sources, built from the same
weights, stay the receivers' transpose and the gradient needs nothing new. The slope of the
boundary condition, $\partial_z v_z = -\frac{\lambda}{\lambda+2\mu}(\partial_x v_x +
\partial_y v_y)$, would be exact for every wave but makes the operators depend on the model.
Points for the slope: the reading error per travelling component $e^{i k_z z}$ (true value 1)
for order 8's interpolation onto the surface:

| $k_z h$ | mirror | one-sided, 4 points | 6 points |
|---|---|---|---|
| 0.2 | 6.9% | 0.05% | 0.02% |
| 0.4 | 13.8% | 0.72% | 0.24% |
| 0.6 | 21.0% | 3.5% | 1.7% |
| 0.8 | 28.5% | 10.6% | 7.6% |
| 1.0 | 36.5% | 24.6% | 24.3% |
| 1.2 | 45.4% | 47.9% | 62.2% |
| 1.4 | 55.2% | 82.4% | 134% |

and on an even profile $\cos(k_z z)$, which a vertically incident P wave has (true slope 0,
which the mirror reads exactly): 4 points $-2.3$% at $k_z h = 0.6$, 6 points 0.06%. Six
points, then: better than the mirror up to $k_z h \approx 1.1$, worse above, where at the
default's sampling only nearly vertical S above about $2.2 f_0$ lies. Measured with
`the_free_surface_excess_by_frequency_and_depth` (now with (a′) and (b′), (a) and (b) with
the continuation), Lamb's survey on finer grids and the physics tests, with it on and off.

**Results.**

- *The kink's excess is gone.* Each end's own excess, per unit $kh_R$: 11.1, 11.3, 11.1,
  10.6 and 9.3% at 7.5–30 Hz read across the mirror; 1.9, 2.4, 2.6, 2.5 and 2.5% with the
  slope (at 15 Hz +0.72 to +0.78% per end instead of +3.27 to +3.29%). Four points left 1.0%
  at 7.5 Hz but 5.9% at 30.
- *Lamb's problem* (order 8; misfit at 150, 240, 330 m and the diagonal; the largest swing):

  | $h$ | mirror | swing | slope | swing |
  |---|---|---|---|---|
  | 10 m | 15.5 / 21.4 / 28.2 / 22.6% | +4.8 to +5.0% | 14.6 / 20.8 / 27.2 / 21.9% | −2.9 to −2.7% |
  | 7.5 m | 10.5 / 13.9 / 18.1 / 14.6% | +5.6 to +5.8% | 9.0 / 12.9 / 17.0 / 13.6% | −1.3 to −1.0% |
  | 5 m | 6.4 / 7.8 / 9.5 / 8.1% | +5.2 to +5.4% | 4.3 / 6.2 / 8.2 / 6.5% | +0.2 to +0.4% |
  | 3.75 m | 4.8 / 5.4 / 6.3 / 5.5% | +4.4 to +4.5% | 2.5 / 3.6 / 4.8 / 3.8% | +0.6 to +0.8% |
  | 2.5 m | 3.3 / 3.5 / 3.8 / 3.5% | +3.3% | 1.3 / 1.7 / 2.3 / 1.8% | +0.7 to +0.8% |

  What is left is mostly the Rayleigh wave's speed (the lateness is unchanged). At 10 and
  7.5 m the swing is now too small: the negative second-order error that the kink had
  cancelled shows.
- *P doubling* (Taylor coefficients, 10, 7.5 and 5 m): 2.53, 2.36 and 2.26% mirrored; 2.86,
  2.38 and 2.27% with the slope. The same limit, the reference's 2.2%: this spherical wave
  spreads sideways at the epicentre, so its $v_z$ has a slope there (about 0.75% over the
  3.4 m the mirror read from), and the mirror's error had partly cancelled the plane-wave
  reference's. At the default (optimised, 10 m) 2.52% becomes 2.85%.
- *Sources stay the receivers' transpose*: reciprocity up to $1.1 \times 10^{-6}$ of the peak
  at order 8 ($7.3 \times 10^{-7}$ mirrored; $1.35 \times 10^{-6}$ at order 4), the
  dot-product test $1.6 \times 10^{-8}$ on the nodes and $9.6 \times 10^{-8}$ between them.
  The larger weights add single-precision round-off.
- *The gradient checks with it on*: still exact, but two need other steps. The walls-and-water
  $v_p$ check's direction curves more: extrapolated $4.8 \times 10^{-3}$, $2.9 \times 10^{-4}$,
  $1.2 \times 10^{-5}$ and $3.5 \times 10^{-5}$ at $h$ = 3.2e-2, 1.6e-2, 8e-3 and 4e-3 (the
  $h^4$ of Richardson's extrapolation, then round-off), so 1.6e-2 fails its 1.5e-4. And the
  time-shift check's step of 1e-3 crosses a lag change (1.6e-3), 5e-4 doesn't (2.1e-4).

**Decision.** Opt-in, `[boundary] surface_slope = true`, off by default; every baseline is
unchanged with it off. `the_surface_slope_keeps_sources_the_transpose_of_receivers` and
`the_surface_slope_takes_the_kink_out_of_lambs_problem` test it on. For surface data, a
land survey's especially, it removes the free surface's first-order amplitude error; it isn't
the default because it trades that for an error at the top of the band, reaches six nodes
down (a near-surface interface within them spoils the slope) and would move the baselines
above. Making the boundary condition's slope work instead would fix all three, at the cost of
operators that depend on the model: the gradient would need their derivative (or the ratio
pinned at the starting model, as $\Delta t$ is). The Rayleigh wave's speed is the free
surface's remaining first-order concern for misfits.

**Reproduce:** `just accuracy the_free_surface_excess_by_frequency_and_depth` (about seven
minutes); `just physics surface_slope`; Lamb's finer grids with `surface_slope = true` in
`survey::config`'s `[boundary]`.

## 2026-11-23 — Marmousi2: the whole section, muted L2

**Question.** Every Marmousi2 inversion so far was of the central 6 km, judged against its own
truth (2026-11-21, "Marmousi2: the mute line without the truth, and a held-out part"). With
gauss's 62 GiB the whole section fits. Does muted L2, the safest variant on the central part,
behave the same on the whole section?

**Method** (`examples/marmousi2/whole.toml`, observed traces from `whole-true.toml`). The
whole section, 17 km by 3.5 km, extruded 5 km along $y$: 681 × 201 × 141 nodes at 25 m
(central: 241 × 41 × 141). Nine explosive shots at 50 m depth from $x$ = 0.5 to 16.5 km every
2 km, 1.2 Hz Ricker; 641 receivers recording $v_x$ and $v_z$ on the seafloor (475 m) from 0.5
to 16.5 km; 3.5 s at $\Delta t$ = 2 ms; order 8, pinned as the central part's. Five L2
iterations for $v_p$ and $v_s$, density as it is, the top 500 m fixed, with the slow seafloor
waves muted. **The settings are the central part's, reused, not tuned on the whole
section:** the start (the section smoothed over 250 m, `25m-smooth`), the mute (keep what
arrives before $|\Delta x| / 600\ \text{m/s} + 0.87$ s, a 0.42 s taper), and L2 itself, the
variant chosen on the central part. The rule from the start's slowest seafloor $v_s$
(`slow_waves_mute`) was not worked out for the whole section. Run on gauss with the binary
built for its CPU, 12 threads.

The error ratio and cosine with the true update are measured as for the parts
(`whole_by_region`, which reads the result): over the free nodes below 500 m within four
nodes of the receivers' plane, the strip the parts' side layers leave them (`ACROSS`, now
applied to every case, which changes nothing for the parts). Over the whole 5 km across,
most of which the survey barely sees, every number came out within 1% of 1. The same
study splits the result into 1 km windows along $x$ and sets each beside the start's $v_s$
under the seafloor against the truth's, as `seafloor_speeds` does for the parts.

**Results.** Misfit (the muted L2 misfit, relative to the start's 0.7308; 23,033,010
unknowns):

| Iteration | 1 | 2 | 3 | 4 | 5 |
|---|---|---|---|---|---|
| Misfit left | 96.2% | 83.1% | 75.1% | 69.9% | 66.2% |
| Largest change | 2.0% | 10.2% | 11.3% | 12.8% | 14.3% |

Every step was the full one at the first trial. Error ratio and cosine by depth band
(iteration 1's model was overwritten before it could be kept), with the parts' muted L2 after
five iterations:

| | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|
| 2 | $v_p$ | 0.967, +0.41 | 0.992, +0.19 | 0.998, +0.14 | 1.000, −0.01 | 1.000, −0.20 |
| | $v_s$ | 0.993, +0.15 | 1.006, −0.19 | 1.002, −0.19 | 1.000, −0.04 | 1.000, +0.17 |
| 3 | $v_p$ | 0.951, +0.41 | 0.988, +0.20 | 0.996, +0.15 | 1.000, −0.00 | 1.001, −0.20 |
| | $v_s$ | 0.988, +0.17 | 1.009, −0.18 | 1.004, −0.18 | 1.000, −0.04 | 1.000, +0.17 |
| 4 | $v_p$ | 0.942, +0.40 | 0.986, +0.20 | 0.995, +0.16 | 1.000, +0.00 | 1.001, −0.20 |
| | $v_s$ | 0.986, +0.18 | 1.011, −0.18 | 1.004, −0.18 | 1.000, −0.04 | 1.000, +0.17 |
| 5 | $v_p$ | 0.937, +0.40 | 0.984, +0.20 | 0.995, +0.16 | 1.000, +0.01 | 1.001, −0.20 |
| | $v_s$ | 0.984, +0.19 | 1.013, −0.18 | 1.005, −0.18 | 1.000, −0.05 | 1.000, +0.17 |
| central, 5 | $v_p$ | 0.916, +0.44 | 0.971, +0.35 | 0.999, +0.05 | 1.000, −0.03 | 1.001, −0.29 |
| | $v_s$ | 0.970, +0.26 | 1.004, −0.05 | 1.001, −0.05 | 1.000, +0.04 | 1.000, +0.13 |
| west, 5 | $v_p$ | 1.167, +0.13 | 1.055, +0.20 | 1.013, +0.17 | 0.997, +0.10 | 1.001, −0.20 |
| | $v_s$ | 0.791, +0.61 | 0.978, +0.26 | 0.999, +0.04 | 1.001, −0.17 | 0.999, +0.29 |

(The west's line was its own 690 m/s, the others' 600 m/s.) By region, after iteration 5:
the seafloor's $v_s$ (true 345 m/s everywhere), the harmonic mean over the 250 m below it,
true / start, the delay over 1 km, mean (largest), then the error ratio and cosine, and for
750–1000 m the window's share of the band's added squared error
$\sum (m - m_\text{true})^2 - (m_0 - m_\text{true})^2$:

| $x$ (km) | start's $v_s$ | 250 m below | delay (s) | $v_p$ 500–750 m | $v_s$ 500–750 m | $v_s$ 750–1000 m | share |
|---|---|---|---|---|---|---|---|
| 0.5–1.5 | 445 | 427 / 450 | 0.12 (0.13) | 0.988, +0.16 | 0.913, +0.59 | 1.002, −0.05 | +0.1% |
| 1.5–2.5 | 447 | 429 / 453 | 0.12 (0.13) | 0.990, +0.14 | 0.949, +0.53 | 0.997, +0.15 | −0.2% |
| 2.5–3.5 | 442 | 430 / 447 | 0.09 (0.12) | 1.013, −0.02 | 0.945, +0.54 | 0.991, +0.36 | −0.7% |
| 3.5–4.5 | 438 | 429 / 443 | 0.07 (0.08) | 0.998, +0.07 | 0.943, +0.53 | 0.995, +0.17 | −0.3% |
| 4.5–5.5 | 443 | 437 / 447 | 0.05 (0.09) | 1.004, −0.02 | 0.950, +0.51 | 1.004, −0.22 | +0.4% |
| 5.5–6.5 | 428 | 417 / 434 | 0.09 (0.17) | 0.992, +0.13 | 0.962, +0.45 | 0.993, +0.28 | −0.6% |
| 6.5–7.5 | 409 | 388 / 420 | 0.20 (0.28) | 0.931, +0.52 | 0.971, +0.35 | 0.992, +0.30 | −0.7% |
| 7.5–8.5 | 420 | 388 / 440 | 0.30 (0.48) | 0.932, +0.62 | 0.992, +0.18 | 0.998, +0.13 | −1.1% |
| 8.5–9.5 | 483 | 403 / 516 | 0.54 (0.80) | 0.874, +0.70 | 0.984, +0.27 | 1.004, −0.15 | +3.2% |
| 9.5–10.5 | 633 | 567 / 660 | 0.25 (0.77) | 0.971, +0.24 | 0.935, +0.37 | 0.978, +0.33 | −5.2% |
| 10.5–11.5 | 448 | 382 / 483 | 0.55 (0.68) | 0.864, +0.75 | 1.005, −0.13 | 1.012, −0.41 | +13.3% |
| 11.5–12.5 | 472 | 382 / 518 | 0.69 (0.75) | 0.873, +0.71 | 0.995, +0.17 | 1.043, −0.84 | +35.8% |
| 12.5–13.5 | 582 | 498 / 615 | 0.38 (0.78) | 0.992, +0.14 | 0.980, +0.21 | 1.032, −0.38 | +21.6% |
| 13.5–14.5 | 540 | 433 / 573 | 0.56 (0.64) | 0.935, +0.43 | 1.006, −0.10 | 1.031, −0.63 | +45.3% |
| 14.5–15.5 | 607 | 555 / 628 | 0.21 (0.41) | 1.008, +0.04 | 0.949, +0.33 | 0.997, +0.08 | −3.4% |
| 15.5–16.5 | 559 | 444 / 598 | 0.58 (0.79) | 0.908, +0.45 | 1.007, +0.02 | 0.983, +0.19 | −8.3% |

Half a period of the 1.2 Hz Ricker is 0.42 s.

- *Over the section, $v_p$ does nearly as well as on the central part, and $v_s$ worse.* At
  500–750 m $v_p$ ends at 0.937 (central 0.916, west 1.167); its update is a slower band just
  under the seafloor, about 200 m/s at the 99.9th percentile of the centre plane (775 m/s at
  most). It gains most east of 6.5 km, 0.864–0.935 in seven of the ten windows there with
  cosines of +0.43 to +0.75, including the windows where $v_s$ drifts. $v_s$ gains 1.6% at the
  top (central 3.0%) and moves away below 750 m, 1.013 and 1.005 with cosines of −0.18
  (central 1.004 and 1.001, −0.05), a little more each iteration.
- *The $v_s$ drift is where the start is cycle-skipped.* In the four windows from 10.5 to
  14.5 km the start's $v_s$ in the 250 m under the seafloor is 23–36% fast and the slow waves
  fall 0.38–0.69 s behind per km on average, up to 0.78 s, past half a period. There
  $v_s$ at 750–1000 m ends at 1.012–1.043 with cosines of −0.38 to −0.84, and those four
  windows hold 116% of the band's added squared error; 8.5–9.5 km adds 3.2% and the other
  windows together take about 20% off. In the west, 0.5–6.5 km, the start is 2–6% fast and the
  delay 0.05–0.12 s:
  there $v_s$ at 500–750 m improves by 4–9% (0.913–0.962, cosines +0.45 to +0.59) and
  barely moves below, as in the western part's own muted run (0.791 at the top, from five
  iterations of its data alone). The windows with a mean delay of 0.20–0.30 s (6.5–8.5,
  9.5–10.5, 14.5–15.5 km) gain too. 15.5–16.5 km, at 0.58 s, doesn't fit: $v_s$ at
  750–1000 m gains there (0.983), and it gets worse at 1000–1500 m instead (1.022).
- *Below 1.5 km nothing moves*, as on the parts.
- The misfit fell further than the central part's muted misfit (to 66.2% of the start's,
  against 0.332 to 0.240 from the first iteration to the fifth there), but the two are of
  different data and not comparable.

*Cost.* The three observed shots missing after an interrupted run took 13 min 17 s (`run
--shots` on a copy of `whole-true.toml` with only those sources, moved to `shot-006`–`008`;
1.7 GiB). The inversion took 25 h 8 min at 10.6 cores on average: the starting misfit and
gradient 3 h 39 min (24.3 min per shot's gradient), then 4 h 18 min per iteration (a trial
of nine forward runs, about 40 min, and the next gradient). Its peak was 48.3 GiB resident
against the plan's 48 GiB (the inversion's own count, 47.7 GiB); 22 GiB with `reconstruct =
true`. The CPU stayed at 62–71 °C and 3.5 GHz throughout, with no swapping.
`whole_by_region` takes a second.

**Decision.** The whole section repeats, within one survey, what the two parts showed
between them (2026-11-23, "Marmousi2: the held-out western part"): where the start predicts
the slow waves within half a cycle, $v_s$ improves; where it doesn't, $v_s$ below 750 m moves
away. One mute line for the whole section can't serve both. A faster line or the per-stage
mute (this entry's first plan) would take from the west what they take from the east, so
neither is worth 25 hours on gauss yet. The lever is a mute decided from the data by
offset, and here also by source: the slow waves' phase against the start's synthetics,
shot by shot and offset by offset (the literature note's "Keep or mute the slow waves").
Nine shots along 16 km give it the regions to tell apart. Try it first on the two parts,
then on the whole section. Until then this run is the whole section's baseline. Its
settings came from the central part, not this section. The delay uses the truth, so it
explains the result but can't choose a mute.

**Reproduce** (on gauss, or a machine with 50 GiB): `vibe-rations run --shots
examples/marmousi2/whole-true.toml` (about 40 min), then `vibe-rations invert
examples/marmousi2/whole.toml` (25 hours on gauss), then `just in marmousi2-study
whole_by_region`, which reads `out/marmousi2/whole` and any `out/marmousi2/whole-it<n>` kept
beside it (copies of the model after each iteration, which the inversion overwrites).

## 2026-11-24 — The inversion against Born's Gauss–Newton solution

**Question.** The gradient matches the exact kernels (2026-11-21, "The gradient against the
exact kernels"), but does an inversion's *model* follow? FWI has no closed form; its
linearisation about a homogeneous full space has. How does our L-BFGS inversion compare with
the analytic Born / Gauss–Newton solution of the same problem [@tarantola1984; @pratt1998;
@fichtner2011], and which of the nonlinearity, the solver's error and the parametrisation
separates them?

**Method** (`studies/analytic_inversion.rs`). A homogeneous full space ($v_p$ = 3000 m/s,
$v_s$ = 1732 m/s, $\rho$ = 2500 kg/m³) at $h$ = 15 m (4.6 points per shortest S wavelength),
77³ nodes with 12 of CPML, the default scheme, $\Delta t$ and the coefficients' band pinned at
the start's, 0.75 s recorded (402 samples of 1.87 ms). Three forces of $10^9$ N (Ricker,
10 Hz) 300 m from the centre on the $-x$, $-y$ and $-z$ axes, each across its line to the
centre; eleven three-component velocity receivers, 300 m out on the $+x$, $+y$, $+z$ axes and
at the corners of a cube ±195 m. The truth is a relative change of $v_s$ alone, a Gaussian
($\sigma$ = 45 m, a quarter of a dominant S wavelength) sampled at the nodes of a coarse
lattice 45 m apart, 5³ = 125 of them, and trilinearly interpolated between them (support
±135 m): the unknowns are those 125 coefficients, which represent the truth exactly.

The Jacobian $J$ (39 798 samples by 125) is built column by column: a node's change of
$v_s$ ($\delta\mu = 2\rho v_s^2\,\delta$, $\delta\lambda = -2\delta\mu$) scatters as a point
moment source whose moment is $\delta c_{ijkl}\,\partial_l u_k$ of the forward field, so its
velocity at a receiver is $h^3 \delta\mu \sum_{ij} \partial_j G_{ni} * S_{ij}$ with
$S_{ij} = \partial_i u_j + \partial_j u_i - 2\delta_{ij}\nabla\cdot\mathbf u$: Stokes's
solution and its spatial derivatives (`common::stokes`) for $S_{ij}$ tabulated every 0.25 ms
with three derivatives and its integral. Each hat's column sums these over the nodes (λ and
μ's normal part) and the shear positions (μ's shear parts, a quarter of each of four nodes),
as the staggered grid samples the model (`J_grid`), or over the nodes alone with every term
there (`J_point`, the continuous Born integral by the nodes' quadrature). Check
(`the_sensitivities_are_the_exact_kernels`, 2 s): $J^\mathsf T r\,\Delta t$ for a 2% faster
medium's residual equals the adjoint kernels integrated against a hat
(`Problem::grid_integral`, `Problem::kernels`), derived the other way round, to
$6 \times 10^{-10}$. $J^\mathsf T J$'s eigenvalues span $3.8 \times 10^3$ (median
$10^{-2}$ of the largest), computed by Jacobi rotations; the damped solution is
$(J^\mathsf T J + \mu\lambda_{\max} I)^{-1} J^\mathsf T \delta d$.

Data: $\delta d$ from Born ($J_\text{grid}$ times the truth) and from the solver (the
truth's traces less the start's). Runs at $+\varepsilon$ and $-\varepsilon$ split the
solver's difference into its odd part (Born's plus $O(\varepsilon^3)$, so what differs from
Born is the solver's own error) and its even part (the nonlinearity's second order). The
inversions, L2 unbalanced (so all minimise $\tfrac12\lVert d - d_\text{obs}\rVert^2$), from
the homogeneous start against the solver's data at +3%, 8 iterations each:

- *on the hats*: the library's `Lbfgs` and `line_search` on the 125 coefficients, the
  solver's gradient (`Inversion::evaluate`) taken onto the hats, no preconditioner;
- *the inversion*: `Inversion::iterate` as it is, every node outside the layers free,
  divided by the source side's illumination.

Each model is scored over the 17³ nodes of the support: the error ratio
$\lVert m - m_\text{true}\rVert / \lVert m_0 - m_\text{true}\rVert$ and the cosine of
$m - m_0$ with the true change; the misfit left as $\chi/\chi_0$, from solver runs.

**Results.** *Born against the solver's data differences:*

| Peak change | $\lVert\delta d\rVert$ / traces' | Born against the solver's | cosine | odd part against Born | even part / $\lVert\delta d\rVert$ | $J_\text{point}$ against $J_\text{grid}$ |
|---|---|---|---|---|---|---|
| +3% | 1.81% | 4.91% | 0.99919 | 0.29% | 5.06% | 0.83% |
| +10% | 5.67% | 16.3% | 0.99169 | 2.57% | 17.9% | 0.83% |

Born is off by the nonlinearity, about 1.6 times the peak change; the solver's own error in
the scattered waves is 0.29% (at 10% the odd part's 2.6% is mostly $O(\varepsilon^3)$). The
grid's sampling of the model moves Born data by 0.83%.

*Gauss–Newton* (error ratio, cosine; $\chi/\chi_0$ left in the solver's runs):

| Data, $J$ | $\mu$ = 0 | $10^{-4}$ | $10^{-3}$ | $10^{-2}$ | $\chi/\chi_0$ at 0 |
|---|---|---|---|---|---|
| Born, +3% or +10% | 0.00% | 0.25% | 1.95% | 10.4% (0.9955) | — |
| solver's, odd part, +3% | 0.76% (0.99997) | 0.84% | 2.32% | 10.7% | — |
| solver's, +3% | 15.3% (0.98857) | 14.8% | 12.2% | 9.9% (0.99637) | 0.20% |
| solver's, +3%, $J_\text{point}$ | 14.6% (0.98935) | 14.2% | 11.9% | 10.4% | 0.20% |
| solver's, odd part, +10% | 7.6% (0.99725) | 7.5% | 7.6% | 13.4% | — |
| solver's, +10% | 46.4% (0.90665) | 44.9% | 38.2% | 21.8% (0.97669) | 2.05% |

($10^{-8}$ and $10^{-6}$ are as 0.) Born data come back exactly undamped: the problem is well
posed on these unknowns. The solver's error alone costs 0.76% of the model; the nonlinearity,
5% of the data at +3%, costs 15%, amplified by the poorly determined directions (damping
helps only by shrinking them: 9.9% at $10^{-2}$). Whether $J$ samples the model as the grid
does changes little (14.6 against 15.3%).

*The gradient and the first step.* The solver's gradient at the start against
$-J^\mathsf T\delta d$ at the support's nodes: 0.01%, cosine 1.00000 (on the hats the same).
72% of its norm lies in the support; the illumination preconditioner ranges from 189 to 473
over the support (1000 at the water level) and takes that share to 64%. The inversion's first
step against $J^\mathsf T\delta d$ in the support: cosine 0.98796; against the
preconditioned $J^\mathsf T\delta d$, 1.00000. So the first step differs from the analytic
gradient by the preconditioner alone, which varies by a factor 2.5 across the target.
Its largest change, 2.00% (`initial_step`), lies 15 m from a source or receiver, where the
kernels are singular.

*Inversions* (misfit left, error ratio, cosine; on the hats, the error against Gauss–Newton
on the solver's data, $\mu = 10^{-4}$; the inversion, the error over the whole grid):

| Iteration | On the hats: $\chi/\chi_0$ | error | cosine | against GN | Inversion: $\chi/\chi_0$ | error | cosine | whole grid |
|---|---|---|---|---|---|---|---|---|
| 1 | 87.0% | 84.6% | 0.908 | 88.7% | 18.0% | 71.4% | 0.869 | 83.0% |
| 2 | 2.64% | 34.2% | 0.940 | 41.1% | 5.13% | 62.6% | 0.883 | 79.1% |
| 3 | 1.19% | 30.7% | 0.955 | 37.7% | 3.02% | 59.0% | 0.893 | 77.3% |
| 4 | 0.55% | 26.8% | 0.966 | 34.2% | 1.99% | 55.9% | 0.907 | 75.2% |
| 5 | 0.39% | 23.9% | 0.972 | 31.6% | 1.20% | 51.5% | 0.926 | 72.3% |
| 6 | 0.23% | 19.2% | 0.982 | 27.8% | 0.99% | 47.2% | 0.942 | 69.8% |
| 7 | 0.09% | 13.2% | 0.991 | 23.2% | 0.69% | 47.2% | 0.943 | 69.3% |
| 8 | 0.05% | 8.6% | 0.996 | 19.3% | 0.59% | 46.7% | 0.945 | 68.6% |

Every line search took the full step at its first try. On the hats, the first step is held
to 2% (`initial_step`) and barely moves the misfit; then L-BFGS passes the Gauss–Newton
solution (15.3%, $\chi/\chi_0$ 0.20%) by the sixth iteration and reaches 8.6% and 0.05%: it
minimises the nonlinear misfit, which Gauss–Newton only linearises once, so the truth is
nearer the nonlinear minimum than Gauss–Newton's step. The inversion with every node free
fits the data almost as well (0.59%) with the support still 47% wrong and the whole grid
69%: the extra unknowns let it explain the data by changes outside the target (from the
first step on: 77% of its norm lay outside the support, its largest change next to a
source or receiver).

**Decision.** No change to the code. The inversion's gradient is the analytic Born
sensitivity to $10^{-4}$, and its first step is $J^\mathsf T\delta d$ times the preconditioner,
exactly; what separates its model from the truth is not the solver (0.3% of the scattered
data, 0.8% of a Gauss–Newton model) but the nonlinearity, which even at a +3% Gaussian
costs a single Gauss–Newton step 15% and which iterating removes, and above all the
parametrisation: on 125 well-posed unknowns L-BFGS recovers the target to 8.6% in 8
iterations, on every node to 47% with a smaller misfit than Gauss–Newton's. A model's error
is a question of what the data determine, and a misfit that falls says little about it
[@fichtner2011resolution]. This is a reason to give the inversion a coarser or regularised
parametrisation (a basis, or a region), not yet a decision.

**Reproduce:** `cargo test --release --test analytic_inversion -- --ignored --nocapture
--test-threads 1`: `born_and_gauss_newton` (7 minutes on gauss's six cores, $J$ in about
a minute) and `lbfgs_against_gauss_newton` (23 minutes); the check, in `just test`.

## 2026-11-24 — Marmousi2: an inversion with its wavefields rebuilt, against checkpoints

**Question.** An inversion can rebuild each gradient run's forward wavefield backwards
instead of replaying it from checkpoints (`[inversion] reconstruct = true`; 2026-11-21, "An
inversion with its forward wavefields rebuilt"). On a small survey the two agreed to
$10^{-7}$–$10^{-6}$, but checkpoints stayed the default until an inversion of a realistic size
had been compared both ways, since water drifts five times more than rock. Over five
iterations on Marmousi2's central part, does the rebuilt run reach the same model?

**Method** (`studies/marmousi2_study.rs`: `l2`, then `l2_rebuilt`, which compares its model
with `l2`'s in `compare_variants`). Five L2 iterations on the central 6 km from the start
smoothed over 250 m, as the 2026-11-21 `l2`, once with checkpoints and once with the
wavefields rebuilt, everything else equal. Built from main at `ecadcb4` (`just mac-test
marmousi2_study`) and run natively on the maintainer's Mac (M1 Max, 32 GiB), one after the
other, single test thread, with desktop apps running alongside.

**Results.**

| | checkpoints (`l2`) | rebuilt (`l2_rebuilt`) |
|---|---|---|
| Misfit as the stage measures it, iterations 1–5 | 0.64184, 0.55273, 0.48380, 0.42256, 0.38212 | the same, to every printed digit |
| Largest change per step | 2.0, 10.1, 11.2, 11.9, 12.8% | the same |
| L2 left after the stage | 57.9% | 57.9% |
| Error ratio and cosine by band | 0.900 / 0.973 at 500–750 m, 0.994 / 1.095, 1.020 / 1.070 ($v_p$ / $v_s$) | the same, to every printed digit |
| Memory (the plan) | 4.41 GiB | 2.44 GiB |
| Wall time | 1,748 s | 2,032 s (+16%) |

The rebuilt model against the checkpointed one, by depth band, $\lVert m_b - m_a\rVert /
\lVert m_a - m_0\rVert$ and the largest $\lvert m_b - m_a\rvert / m_a$:

| | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|
| $v_p$ | $6.6 \times 10^{-6}$, $3.1 \times 10^{-6}$ | $1.1 \times 10^{-5}$, $1.2 \times 10^{-6}$ | $9.2 \times 10^{-6}$, $8.1 \times 10^{-7}$ | $9.9 \times 10^{-6}$, $2.0 \times 10^{-7}$ | $3.0 \times 10^{-4}$, $1.1 \times 10^{-4}$ |
| $v_s$ | $3.6 \times 10^{-6}$, $2.6 \times 10^{-6}$ | $3.2 \times 10^{-6}$, $1.8 \times 10^{-6}$ | $2.7 \times 10^{-6}$, $1.2 \times 10^{-6}$ | $4.0 \times 10^{-6}$, $3.1 \times 10^{-7}$ | $7.4 \times 10^{-5}$, $1.8 \times 10^{-5}$ |

- *The rebuilt inversion is the checkpointed one* to about $10^{-5}$ of the update down to
  2.5 km, and pointwise to $3.1 \times 10^{-6}$ of the model: single-precision drift, as on
  the small survey, and far below anything the error ratios resolve. The water's larger drift
  doesn't accumulate over five iterations.
- *The deepest band differs most* ($3.0 \times 10^{-4}$ of an update that is itself tiny
  there, error ratios 1.003 and 0.999; pointwise $1.1 \times 10^{-4}$). It lies just above
  the bottom absorbing layer, so drift from the band around the layers is the likely cause;
  not traced.
- *The `l2` run reproduces the 2026-11-21 one to every printed digit*, so neither the defaults
  changed since (band-limited layers and exact positions, which don't apply to models from
  files with sources and receivers on nodes) nor macOS against Linux moves this case.
- It took 16% longer, one run each on a desktop with other work, so indicative only.

**Decision.** For inversions, rebuilding the wavefields is as good as checkpoints at this
size: use `reconstruct = true` wherever memory binds. The whole section, for example, needs
22 GiB rebuilt against 48 with checkpoints, so it fits two at once on gauss, or on a 64 GiB
machine. Making it the default trades roughly 16% more time for 45% less memory. That is the
maintainer's call, not made here. The open question is closed for the central part; the
whole section rebuilt (22 GiB) wasn't run, since the Mac had 13 GiB free.

**Reproduce:** `just in marmousi2-study l2` and then `l2_rebuilt` (about 40 minutes each in
the dev container; 29 and 34 natively on the Mac: `just in mac-test marmousi2_study`, then
`out/mac/marmousi2_study l2 --ignored --exact --nocapture --test-threads 1` and the same for
`l2_rebuilt`).

## 2026-11-24 — Inversions rebuild their wavefields by default

**Question.** Rebuilding the forward wavefields backwards reached the checkpointed model to
about $10^{-5}$ of the update over five iterations on Marmousi2's central part, in 45% less
memory and about 16% more time (previous entry). Should it be the default for inversions,
and does switching move any baseline?

**Method.** `[inversion] reconstruct` now defaults to `true` (`false` replays checkpoints, bit
for bit as before); `gradient` is unchanged and still replays unless given `--reconstruct`.
The unit tests that compared the two ways now name checkpoints explicitly
(`rebuilding_the_wavefield_inverts_alike`, the memory plan's variants in
`counts_what_an_inversion_allocates`), and the Marmousi2 study `l2_rebuilt` became
`l2_checkpointed`, the other way round. `just physics` on main (`3c68b63`) and on the change,
both on gauss, compared line by line with timings set aside; then `just ci`.

**Results.** The 143 lines `just physics` prints are identical, including the sphere
inversion (17.9% of its misfit and 91.9% of the $v_s$ anomaly left after 3 iterations, now
with the wavefields rebuilt) and the inversion's finite-difference check ($4.9 \times
10^{-6}$ at $h = 10^{-2}$). `just ci` passes.

**Decision.** The maintainer's: inversions rebuild by default. The baselines in `AGENTS.md`
stand. A plan made with `memory --invert` now shows the rebuilt peak first and the
checkpointed one second ("with reconstruct = false"). The whole section's inversion needs 22
GiB by default, 48 with checkpoints.

**Reproduce:** `just physics` before and after, compared with
`diff <(grep -v '^test ' before.log | sort) <(grep -v '^test ' after.log | sort)` once
timings are masked; `just memory examples/marmousi2/central.toml --invert`.

## 2026-11-25 — Marmousi2: the slow-wave phase check

**Question.** The slow seafloor waves help $v_s$ where the start predicts them within half a
cycle and hurt it where it doesn't: on the western part L2 alone does best, on the central
part muting them does (2026-11-23, "Marmousi2: the held-out western part"), and the whole
section shows both region by region (2026-11-23, "Marmousi2: the whole section, muted L2").
Can the observed data and the start's synthetics alone, without the truth, decide where to
keep them, and does one such rule give the better variant on both parts? The test is the one
the literature note proposes ("Keep or mute the slow waves", "A test for both parts"): the
phase difference at a low frequency after the slow waves' line, continuous along offset
[@shah2012], within half a cycle [@fichtner2011].

**Method.**

- *The check* (`studies/marmousi2_study.rs`: `phase_check`, `phase_limits`,
  `continuous_limit`). For each part, the observed traces (the truth's runs, as the
  inversions make them) and the start's synthetics, five shots each. The window is the
  complement of the slow waves' mute: what it would remove after the line `slow_waves_mute`
  works out from each part's start and source (616 m/s on the central part, 690 on the
  western, from 0.87 s with a 0.42 s taper), tapered over the record's last 0.42 s. That line,
  not the 600 m/s one the central runs used, because the rule must come from the start alone,
  and the window should hold exactly what the mute removes. For each trace and component
  $c$, $Z_c = \sum_m w_m d_m e^{-i\omega t_m}$; the phase difference is
  $\Delta\varphi = \arg \sum_c w_c Z^\text{syn}_c \bar Z^\text{obs}_c$, with $w_c$ the
  components' balancing weights from the observed traces. That sum is the cross term of the
  balanced L2 misfit at that frequency, so both components count as the misfit weighs them;
  positive means the observed arrivals lag. Along each side of each shot, from the first
  receiver beside the source (25 m; the source's own, where $v_x$ vanishes, is left out)
  outwards, the phase is unwrapped, and the limit is the offset where it reaches $\pm\pi$
  (interpolated), or the last before a step of more than $\pi/2$ between neighbours 25 m
  apart (a drift of even 0.8 s/km moves it 0.15 rad per receiver at 1.2 Hz), or 25 m if
  it already exceeds $\pi/2$ there. Past the offset where the line meets the record's end
  (about 1.6 km on the central part, 1.8 on the western) the window is empty: nothing to judge
  and nothing for the mute to remove. Frequencies: 0.6 and 1.0 Hz (the stages' corners),
  1.2 Hz (the source's peak, standing for the unfiltered traces), and 2.4 Hz (where the
  Ricker's amplitude is a fifth of its peak's). Each component alone is printed too.
- *The check of the check* (`predicted_limits`, uses the truth): the phase $2\pi f\tau$ a
  wave along the seafloor gathers from the shot to each receiver, $\tau$ the sum over the
  columns between of the harmonic mean slowness in the 250 m under the seafloor, true less
  start's (as `seafloor_speeds`), and where it reaches $\pi$.
- *The misfit change* (`[[inversion.mute]]` and `[[inversion.stage.mute]]`: `shot`, `spare`,
  `spare_taper`; `misfit::mute_weight`, `misfit::for_shot`). A mute can act on one shot only
  and spare signed offsets $[a, b]$ (negative towards $-x$; `misfit::offsets` now carries the
  side as its sign, and the line goes by the distance), coming in beyond them over
  `spare_taper` metres with a half cosine: with $s(x)$ rising from 0 to 1, the weight is
  $1 - s(x)\,(1 - w(t, x))$. It is still a fixed weight by time and receiver, decided before
  the stage and held through it, so the misfit stays smooth and its adjoint exact: the
  pair $\langle FMx, y\rangle = \langle x, MFy\rangle$ holds to $10^{-12}$ with spared
  offsets (`spared_offsets_keep_the_transpose`), the weights are checked
  (`mutes_spare_offsets_and_shots`), and without the new keys they are computed as before,
  bit for bit. A mute for another shot weighs 1 rather than being dropped, so every shot
  holds what the memory plan counts. Per shot and per side, because the check's limits
  differ that much (below: 300 to 1,500 m on the central part at 1.2 Hz, the two sides of
  one shot 300 and 1,500 m).
- *The rule* (`phase_mutes`). For each shot with a side cut short, one mute for that shot:
  the slow waves' line, sparing each side out to its limit less the offset taper, which is
  the distance the line moves over its time taper ($616 \times 0.42 = 259$ m; 290 m in the
  west), so that what it keeps whole lies within $\pm\pi$. A side passed to its window's end
  is spared entirely; a shot passed on both sides gets no mute.
- *The inversions*, as `muted_l2` and `west_muted_l2`: five L2 iterations from the start
  smoothed over 250 m, with the rule's mutes from the 1.2 Hz limits (`central_phase_checked_l2`,
  `west_phase_checked_l2`); the frequency stages (0.6 Hz twice, 1.0 Hz twice, all once) with
  each stage's mutes from its own frequency's limits (`central_phase_checked_stages`,
  `west_phase_checked_stages`); and, after the first results, L2 with the 2.4 Hz limits
  (`central_phase_checked_l2_at_2f0`, `west_phase_checked_l2_at_2f0`). The limits are from
  the start's synthetics, once, not re-measured at each stage's start. The wavefields were
  rebuilt backwards (`reconstruct = true`, the default since 2026-11-24, which agrees with
  checkpoints to about $10^{-5}$ of the update). Run on gauss in the dev container, one at a
  time.

**Results: the check.** Limits by shot (source at 1–5 km) and side, left / right, in metres,
for both components together; "all" is every offset whose window holds anything; π: the
phase reached it; jump: a step over $\pi/2$; then what the truth's delays predict, capped at
the window's end.

| part | f (Hz) | shot 0 | shot 1 | shot 2 | shot 3 | shot 4 |
|---|---|---|---|---|---|---|
| central | 0.6 | all / 1100 π | all / 1175 jump | 937 π / 1188 π | 1109 π / all | 1484 π / all |
| | truth | 500 / 1600 | 1500 / 1600 | 1600 / 1600 | 1600 / 1500 | 1600 / 500 |
| | 1.0 | all / 769 π | all / 749 π | 641 π / 627 π | 1074 π / all | 1484 π / all |
| | truth | 500 / 1600 | 1500 / 1178 | 1500 / 1360 | 1104 / 1191 | 1509 / 500 |
| | 1.2 | all / 764 π | all / 300 jump | 609 π / 580 π | 1021 π / 513 π | 391 π / all |
| | truth | 500 / 1591 | 1500 / 1072 | 1201 / 813 | 926 / 1050 | 1197 / 500 |
| | 2.4 | all / 275 jump | all / 575 jump | 350 jump / 550 jump | 550 jump / 487 π | 934 π / all |
| | truth | 500 / 924 | 885 / 650 | 529 / 288 | 640 / 618 | 440 / 348 |
| west | 0.6 | all / all | all / all | all / all | all / all | all / all |
| | 1.0, 1.2 | all / all | all / 1700 jump | all / all | 750 jump / all | all / all |
| | 2.4 | all / all | all / 1700 jump | all / all | 675 jump / all | all / all |
| | truth | all at every frequency, except 1737 m on shot 0's right at 2.4 Hz | | | | |

The windows reach 500 m left of shot 0 and right of shot 4, 1.5 km on the other short sides,
1.6 km (central) and 1.8 km (west) elsewhere. The check took 124–127 s per part (five forward
runs of the start and the spectra), and 8.4 minutes with the truth's runs.

- *It tells the parts apart.* In the west it passes 8 of 10 sides to the window's end at
  every frequency, as the truth predicts; in the centre it cuts 6 of 10 sides short at 1.2
  Hz (300–1,021 m) and 4 even at 0.6 Hz (937–1,484 m), and the truth predicts cuts at 1.0 Hz
  and above.
- *It is conservative against the truth's delays in the centre at 1.2 Hz*: 300–1,021 m where
  the delays give 813–1,591 m. At 1.0 Hz on shots 3 and 4 they agree within 30 m (1,074 against
  1,104, 1,484 against 1,509 m). The window holds whatever arrives after the line, not the
  slow waves alone, and the delays are a 1D estimate of the slow waves only, so neither is
  exact; the literature note's linear estimate (1.1 km at 1.2 Hz, 2.2 km at 0.6) is of the
  same order.
- *Two false cuts in the west*: shot 1's right side at 1.7 km, at the window's end where the
  window is shorter than a period, and shot 3's left at 750 m (the phase goes +0.68 at 500 m,
  +2.08 at 750 m, then jumps), where the truth predicts no cycle skip; the phase there is of
  another arrival, or of interference, not traced.
- *Each component alone* is noisier: $v_x$ alone fails at once on several sides ("start"),
  because near the source it is small and its phase meaningless; summed with the balancing
  weights, $v_z$ carries the near offsets and $v_x$ the far.

**Results: the inversions.** Error ratio and cosine with the true update after five
iterations ($v_p$ / $v_s$ error ratio by band; full rows in the logs):

| | part | L2 left | 500–750 m | 750–1000 m | 1000–1500 m |
|---|---|---|---|---|---|
| L2 | central | 57.9% | 0.900 / 0.973 | 0.994 / 1.095 | 1.020 / 1.070 |
| | west | 17.3% | 1.227 / 0.714 | 0.988 / 1.018 | 0.986 / 0.935 |
| L2, muted | central | 85.7% | 0.916 / 0.970 | 0.971 / 1.004 | 0.999 / 1.001 |
| | west | 41.3% | 1.167 / 0.791 | 1.055 / 0.978 | 1.013 / 0.999 |
| L2, the check's mutes at 1.2 Hz | central | 64.3% | 0.907 / 0.968 | 0.982 / 1.062 | 1.007 / 1.037 |
| | west | 17.4% | 1.226 / 0.714 | 0.988 / 1.013 | 0.985 / 0.938 |
| L2, the check's mutes at 2.4 Hz | central | 63.7% | 0.903 / 0.966 | 0.980 / 1.059 | 1.011 / 1.036 |
| stages (central: unmuted; west: muted after 0.6 Hz) | central | 93.2% | 0.976 / 0.946 | 1.001 / 0.987 | 1.020 / 1.044 |
| | west | 64.0% | 1.006 / 0.911 | 0.987 / 0.993 | 0.992 / 0.983 |
| stages, the check's mutes per stage | central | 92.9% | 0.975 / 0.949 | 1.000 / 0.988 | 1.017 / 1.034 |
| | west | 64.9% | 1.010 / 0.934 | 0.989 / 0.989 | 0.991 / 0.978 |

Cosines, central / west, for the check's L2 at 1.2 Hz: $v_p$ +0.42, +0.19, −0.08 / +0.05,
+0.26, +0.19; $v_s$ +0.26, −0.11, −0.16 / +0.70, +0.31, +0.35. Over every free node $v_p$
1.000 / 1.002, $v_s$ 1.002 / 0.998. Every step was the full one at the first trial. Wall
times: 5,296 s (central L2), 6,498 s (west L2, with other work on gauss for most of it),
6,756 s and 6,943 s (the stages), and 6,986 s (central L2 at 2.4 Hz, gauss shared with other work); the central part's earlier runs took about
2,800 s on the Mac's container, so gauss runs these about twice as long (its 6 cores, and
rebuilding the wavefields).

- *In the west the rule keeps the slow waves, and so does what L2 does there*: it mutes two
  sides of 10, beyond 1.4 km and 460 m, and the result is L2's to within 0.005 (1.226 / 0.714,
  0.988 / 1.013, 0.985 / 0.938). The plain mute's losses ($v_p$ 1.167 at the top, 1.055 at
  750–1000 m; $v_s$ 0.791) don't happen.
- *In the centre it goes part of the way from L2 to the mute.* $v_s$ below 750 m moves away
  less than with L2 (1.062 and 1.037 against 1.095 and 1.070) but still away (cosines −0.11,
  −0.16), where the plain mute holds it (1.004, 1.001); $v_p$ at 750–1000 m gains a little
  (0.982, between 0.994 and 0.971). So the slow waves the check keeps, within $\pm\pi$ at
  1.2 Hz out to 300–1,000 m, still turn $v_s$ the wrong way below 750 m. The full-band misfit
  also fits frequencies above 1.2 Hz, for which those offsets are already beyond half a cycle:
  at 2.4 Hz the check's limits fall to 275–934 m on the cut sides.
- *With the stages the mutes change little*: on the central part the 0.6 and 1.0 Hz limits keep
  most of what the stages see, and the result is the unmuted stages' within 0.01; in the west
  (two sides muted from 1.0 Hz on) it lies near the stages muted after 0.6 Hz, $v_s$ a little
  worse at the top (0.934 against 0.911) and a little better below.
- *Cutting at 2.4 Hz instead changes nothing that matters* on the central part (spares of
  16–675 m on the cut sides instead of 41–762 m): $v_s$ 1.059 and 1.036 below 750 m, against
  1.062 and 1.037; $v_p$ 0.903, 0.980, 1.011. So it isn't that the 1.2 Hz limits were too
  generous: what still turns $v_s$ away is in the slow waves the check passes at every
  frequency, on the sides it keeps whole (shot 1's left to 1.5 km, shots 0's left and 4's right
  to 500 m) or at the shortest offsets, or it isn't in the slow waves. Not split further.
  The western run at 2.4 Hz (`west_phase_checked_l2_at_2f0`) was stopped unfinished: its mutes
  differ from the 1.2 Hz run's on one side by 75 m (spare 385 against 460 m), and with the
  central result unchanged it couldn't decide anything.

**Decision.** The check does what it was built for: from the data and the start alone it
tells the western part, where the start predicts the slow waves within half a cycle, from the
central part, where it doesn't, shot by shot and side by side, and its limits are of the order
the truth's delays give (shorter in the centre at 1.2 Hz). As a rule for the mute it is safe:
on neither part is the result worse than L2's by more than 0.007 in any band, and in the west it keeps what made L2 the best
variant there, which the plain mute lost. But it doesn't give the better variant on both
parts: in the centre it recovers only a third to a half of what the plain mute gained for $v_s$
below 750 m (1.062 / 1.037 against L2's 1.095 / 1.070 and the mute's 1.004 / 1.001), at 1.2 or
2.4 Hz alike. Within half a cycle is necessary for the slow waves to help, not sufficient:
in the centre the slow waves the check passes still push $v_s$ below 750 m the wrong way,
plausibly because the start's shallow $v_s$ is 18% fast and an L2 update of the slow waves
puts part of that error deeper, which no phase test of the data can see. So no mute default
still; the check is worth keeping as a QC (eight minutes) and as the way to place a mute
where one is wanted. The whole section (25 hours) is not yet worth running with this rule:
it would keep the west's gain where the start is good and recover a third to a half of the loss
where it isn't. Next, cheaper: split the central gradient by the check's mutes (as
`misfit_by_mute` did by the line), to find which kept slow waves turn $v_s$ away; and a
better shallow start (slowness averaged, as the literature note suggests), which would make
the check pass more often for the right reason.

**Reproduce:** `just in marmousi2-study phase_check` (8.4 minutes on gauss), then
`central_phase_checked_l2`, `west_phase_checked_l2`, `central_phase_checked_stages`,
`west_phase_checked_stages`, `central_phase_checked_l2_at_2f0` and
`west_phase_checked_l2_at_2f0` (90–115 minutes each on gauss; each runs the check first);
`cargo test --release --lib spare` for the mutes' unit tests.

## 2026-11-25 — Faster updates: AVX2 chosen at run time, bands of rows, one correlation pass

**Question.** The solver is said to be limited by memory bandwidth (gauss ran
`examples/layered.toml` at about 90 Mcells/s from the image, 104 built for its CPU). Where can
the time go without changing a bit of the results: compiling the loops for AVX2 at run time,
so that the default build still runs on any x86-64 CPU; reading each plane fewer times; and
the gradient's own passes?

**Method.** Three changes, each kept only if bit for bit:

1. *AVX2 at run time* (`src/simd.rs`, `solver::sweep`): the update loops and strain rates
   compiled twice, for the target and under `#[target_feature(enable = "avx2")]` without FMA,
   chosen by `is_x86_feature_detected!`; everything called in the loops `#[inline(always)]`,
   so the AVX2 copy compiles it with AVX2. Rust never contracts $a b + c$, so both copies round
   alike. `VIBE_RATIONS_SIMD=off` runs the plain copy; `run.json` and the set-up summary say
   which ran (`kernels`).
2. *Bands of rows* (`solver::blocks`, `block_size`): the updates split the interior into
   blocks of whole rows, four rows a band, each a whole column of planes worked through
   upwards, instead of one plane per task, so that of the $2L$ planes of three fields the
   $z$-derivatives read for one plane all but one were read for the previous plane a moment
   before. The tasks write disjoint rows of shared arrays through a small unsafe wrapper
   (`Shared`, `Outputs::row`), sound because the blocks tile the interior (a unit test checks
   every output and CPML memory value is handed out exactly once).
3. *The gradient's correlations in one pass* (`gradient.rs`): the stiffness terms, the density
   terms and the illumination read and wrote the 64-byte-per-node sums in three passes; the
   adjoint step leaves the adjoint strain alone, so one pass after it does all three, and the
   adjoint strain rate is added into the adjoint strain in place
   (`Solver::add_strain_rate`).

*Bit for bit.* At each commit, on gauss: `just test`; `just physics` with AVX2 and with
`VIBE_RATIONS_SIMD=off`, every line identical to main's (`f23c598`) once timings are masked;
and every output file of seven runs identical byte for byte to main's binary's (`run.json`
apart from its new `kernels` line): `examples/layered.toml` (free surface, snapshots), a
sphere survey `run --shots` and all at once, its `gradient` replayed and rebuilt
(`--reconstruct`), a two-iteration `invert`, and the central Marmousi2 gradient: 110 files,
with AVX2 and with the plain loops, on 12 threads, and the 99 besides the central gradient's
on 1 thread, either way (the same at the earlier commits, but for the plain loops on 1 thread
at the second). Unit tests run both copies and
compare every value: a run with sources, a free surface and layers with their sponge, its
strain rates and its steps back; a gradient, replayed and rebuilt; blocks of several shapes
against whole planes; the strain rate added in place against written first.

*Timing.* On gauss (Xeon E5-1650 v3, 6 cores, 12 threads, 15 MiB L3, 4 × DDR4-2133), idle: a
driver waited until nothing else ran before each run and discarded any run that something
else overlapped. Cases: `examples/layered.toml` as it is (129 × 129 × 81, 1,666 steps,
snapshots); Marmousi2's central part forward (`central-true.toml`, 241 × 41 × 141, 1,750
steps, five sources at once); the whole section's grid for 300 steps (`whole-true.toml` at
0.6 s, 681 × 201 × 141); and the central part's gradient (`central.toml` against
`central-true.toml`'s traces, checkpoints). Mcells/s are the run's own (interior nodes ×
steps / time stepping), the gradient's its wall time. Builds: the default (no `RUSTFLAGS`, as
the image) and the host's (`-C target-cpu=native`), of main and of each commit; three runs
each, medians with the range where it isn't a single value.

**Results.** Forward, 12 threads, Mcells/s:

| Build | `layered.toml` | central part | whole section |
|---|---|---|---|
| main, default | 91 | 102 | 85 (85–86) |
| main, native | 103 (103–104) | 118 | 108 |
| AVX2 at run time | 101 (101–102) | 117 (116–117) | 108 |
| the same, `VIBE_RATIONS_SIMD=off` | 91 | 102 (101–102) | 85 |
| and bands of rows (final), default | **111** | **117** (117–118) | **114** (114–115) |
| the same, `VIBE_RATIONS_SIMD=off` | 99 | 100 | 85 |
| the same, native | 112 | 117 | 114 (114–115) |

On 6 threads, one per core, `layered.toml` runs at 74 (main, default), 95 (main, native) and
106 (final, default or native). The central part's gradient, wall time: main 119.4 s
(default; 119.3–119.4) and 106.9 s (native); AVX2 at run time 107.3 s; and bands of rows
107.1 s (107.1–107.3); and one correlation pass **102.5 s** (102.1–102.5), plain 116.9 s,
native 99.7 s.

- *The default build gains 15–34% forward* (22% on `layered.toml`, 15% on the central part,
  34% on the whole section), 43% on 6 threads, and 14% on a gradient. Built for the CPU it
  is now within 1–3% of that, so a native build no longer pays.
- *AVX2 gives the native build's gain* (11–27%) with the default build: the copy compiled for
  AVX2 is what `target-cpu=native` was buying. So the default build was limited by its
  arithmetic as much as by memory.
- *The bands pay on the grids whose planes leave the cache*: with AVX2 the whole section
  108 → 114 and `layered.toml` 101 → 111; the central part, whose planes are small (about
  50 KB a field) and whose 41 rows make only 11 bands for 12 threads, 117 → 117, and its
  gradient 107.3 → 107.1 s. The whole section is
  now faster than `layered.toml` instead of slower. With the plain loops they gain on
  `layered.toml` (91 → 99) and nothing elsewhere (central 102 → 100, whole 85 → 85).
- *The correlation pass* takes 4.3% off a gradient (107.1 → 102.5 s).

What didn't pay (one run each unless marked; [x, y, z] the block's nodes, whole columns
unless said):

- *Parts of rows* (x-tiles): the whole section 114 (whole rows, bands of 4) against 101 and
  92 for rows cut in 2 and 3, and 89, 82, 77 and 65 cut in 4 to 11 with wider bands; the
  central part 117 against 91 for halves. Shorter rows defeat the hardware prefetchers, and
  every part of a row reads its $x$-halo again.
- *Other bands*: of 2 rows, 108, 111 and 112 on `layered.toml`, the central part and the
  whole section (three runs each) against 111, 117 and 114 for 4; of 6 rows on the whole
  section, 111. Wider bands in whole columns leave too few tasks for 12 threads: 8 rows give
  `layered.toml` 17 and ran at 82, 16 rows in two columns 86, 12 rows in two columns 104; in
  columns of 27 planes, 8 rows ran at 112 against 116 for 4.
- *Shorter columns*, for more tasks: `layered.toml` gains in columns of 27 planes (116
  against 111, three runs each), the central part loses (108 in columns of 47, 105 with bands
  of 3 rows in columns of 71, three runs each, against 117). Whole columns are kept: the
  bigger grids matter more, and a rule by grid would be tuned to three grids.
- Not tried: fusing the velocity and stress sweeps a few planes apart (the sources, the free
  surface's mirrors, the sponge and `step_back_with` make it delicate, and the measured case
  for it isn't there yet); anything that changes the layout, the precision or the rounding
  (FMA), which would change the results.

**Decision.** All three changes are in: results identical bit for bit, the default build as
fast as a native one, 15–34% faster forward and 14% on a gradient on gauss. The solver image
needs no change: built for baseline x86-64, it picks AVX2 itself. Keep every function called
in the loops `#[inline(always)]` (a call left out of line runs the plain code inside the
AVX2 copy, silently slower) and never use `mul_add` or enable FMA there. Apple silicon and
the browser run only the plain loops, with the bands; not measured on the Mac yet, where the
plain loops gained on `layered.toml` and lost 2% on the central part on gauss. gauss's
`/srv/data/bin/vibe-rations-native` was rebuilt from this branch (the old one kept as
`.before-perf`), though the default build now does as well.

**Reproduce.** On gauss, build main and each commit with `cargo build --release` and with
`RUSTFLAGS="-C target-cpu=native"`; then three times each, nothing else running:
`vibe-rations run examples/layered.toml`, `run examples/marmousi2/central-true.toml`, `run` a
copy of `whole-true.toml` with `duration = 0.6`, and `gradient examples/marmousi2/central.toml
--observed <central-true's run>`, with and without `VIBE_RATIONS_SIMD=off`, and with
`RAYON_NUM_THREADS=6`. For identity: `just physics` with and without `VIBE_RATIONS_SIMD=off`
against main's, timings masked, and `cmp` on every output file of the runs above.

## 2026-11-26 — The faster updates on the Mac

**Question.** The faster updates (previous entry) were measured on gauss. Apple silicon gets
only two of the three changes, the bands of rows and the one correlation pass: it has no AVX2
copy, and its plain loops compile with NEON. What do they do natively on the maintainer's Mac,
where every Marmousi2 study since 2026-11-23 has run?

**Method.** Two binaries built with `just in mac`: main just before the merge (`abd7477`), from
an export of that commit under `out/` with a target directory of its own, and main after it
(`cf68d48`). Both ran natively on the M1 Max (8 performance cores in two clusters with 12 MiB
of L2 each, 2 efficiency cores, 32 GiB, macOS 27.2), on rayon's default 10 threads, the four
cases of the previous entry: `examples/layered.toml` as it is; Marmousi2's central part
forward (`central-true.toml`); the whole section's grid for 300 steps (`whole-true.toml` at
0.6 s); and the central part's gradient (`central.toml` against the after binary's run of
`central-true.toml`, checkpoints). Each case ran before, after, after, before, 15 s apart, so
a drift in the machine's speed falls on both alike. Mcells/s are the run's own, wall times
from `/usr/bin/time`. The desktop was in use: the other processes took 0.5 to 2 cores during
the runs (`ps`, every 5 s). Then the central part forward on 1, 4, 8 and 11 threads
(`RAYON_NUM_THREADS`), before and after, one run each; then the `l2` study with the after
code.

**Results.** Two runs each:

| Run | Nodes × steps | Before | After | Change |
|---|---|---|---|---|
| `examples/layered.toml` | 1.35 M × 1,666 | 199, 223 Mcell/s (11.6, 10.2 s) | 221, 237 Mcell/s (10.3, 9.6 s) | +9% |
| central part forward | 1.39 M × 1,750 | 239, 234 Mcell/s (10.4, 10.6 s) | 199, 197 Mcell/s (12.4, 12.5 s) | −16% |
| whole section's grid, 300 steps | 19.3 M × 300 | 283, 281 Mcell/s (21.3, 21.4 s) | 316, 320 Mcell/s (19.0, 18.8 s) | +13% |
| central part's gradient, checkpoints | 1.39 M × 1,750 | 53.4, 49.2 s | 62.2, 61.0 s | +20% time |

The central part forward by threads, Mcells/s, one run each (10 is the pair above):

| Threads | 1 | 4 | 8 | 10 | 11 |
|---|---|---|---|---|---|
| before | 53 | 146 | 224 | 237 | 237 |
| after | 49 | 133 | 196 | 198 | 197 |
| change | −8% | −9% | −13% | −16% | −17% |

- *Bit for bit.* Every output file of the 24 timed runs (traces, snapshots, gathers, gradients) is
  identical between the two binaries, besides the timings in `run.json` and `gradient.json`
  and `run.json`'s new `kernels` line (`plain`).
- *Large planes gain*: the whole section's grid 13% (282 → 318 Mcell/s) and `layered.toml`
  9% (211 → 229), within the desktop's noise (the first before run shared the machine with 2
  cores of other work; against the second alone, 3%). On gauss the same build gained 34% and
  22%, most of it from AVX2; there the bands alone, with the plain loops, gave 0% and 9%.
- *The central part loses*: 16% forward and 20% on its gradient (51.3 → 61.6 s), where the
  plain loops lost 2% on gauss. On one thread, where no balance can be lost, the bands are 8%
  slower: a band of 4 rows reads $2L = 8$ rows more for its $y$-derivatives, and a plane of
  this grid (241 × 41) is about 50 KB a field, so the $2L$ planes of three fields a plane's
  update reads (about 1.2 MB) already stayed in the 12 MiB L2 and marching up a column saves
  nothing. The loss then grows with the threads, consistent with 41 rows making only 11
  whole-column tasks for 10 threads, two of them on efficiency cores, so each sweep waits for
  its slowest task; 141 one-plane tasks balanced across them before.
- *The Mac against gauss*, both after: 2.1 times faster on `layered.toml` (229 against 111
  Mcell/s), 1.7 on the central part (198 against 117), 2.8 on the whole section's grid (318
  against 114), and 1.7 on the central gradient (61.6 against 102.5 s), where it was 2.3
  before (51.3 against 119.4 s).
- *The `l2` study* (five L2 iterations on the central part, wavefields rebuilt, as
  `l2_rebuilt` ran natively on 2026-11-24 at `ecadcb4`) reached the same model byte for
  byte ($v_p$, $v_s$ and $\rho$ files identical): 57.9% of the start's L2 left and the same
  error ratios and cosines by depth to every printed digit. It took 2,586 s by its own clock
  against 2,032 s (+27%): set-up 488 against 346 s, iterations 395–423 against 285–437 s.
  Indicative only: the Mac went to idle sleep 18 minutes in and was woken 3.5 hours later.
  The study's clock leaves the sleep out (`/usr/bin/time` counted 13,995 s), but about
  1,000 s of the run fell in macOS's brief maintenance wakes meanwhile.

**Decision.** Nothing changed in the code. The bands pay on the Mac where they paid on gauss,
on large grids, but the central Marmousi2 part, which every Marmousi2 study runs, is now
about 20% slower there than before the merge, and an inversion of it 27%. A split chosen by
the grid and the threads (whole planes, or shorter columns, when the bands are few for the
threads) could recover it, but shorter columns lost 8–10% on the central part on gauss, so it
needs measuring on both machines before it is worth a rule; it is in the open questions.

**Reproduce.** `just in mac`; for the before binary, `git archive abd7477 | tar -x -C
out/src-before`, then `docker compose -f .devcontainer/compose.yaml exec -T -w
/workspaces/vibe-rations/out/src-before -e
CARGO_TARGET_DIR=/home/dev/.cache/target/before-abd7477 dev just mac` and copy its
`out/mac/vibe-rations` out. Natively, alternating the binaries: `run examples/layered.toml`,
`run examples/marmousi2/central-true.toml`, `run` a copy of `whole-true.toml` with `duration =
0.6` and its model paths made relative to the copy, and `gradient
examples/marmousi2/central.toml --observed <central-true's run>`; the central part again with
`RAYON_NUM_THREADS` 1, 4, 8 and 11; `cmp` on every output file. The study: `just in mac-test
marmousi2_study`, then `caffeinate -i out/mac/marmousi2_study l2 --ignored --exact
--nocapture --test-threads 1`, and `cmp` its `out/marmousi2/study/l2/stage-0` with the
earlier run's.

## 2026-11-26 — Marmousi2: a start smoothed through its slownesses, the check's split, and a hard seabed

**Question.** In the centre the slow seafloor waves turn $v_s$ below 750 m the wrong way even
where the phase check keeps them (previous Marmousi2 entry). Three questions, each part-sized:
does a start smoothed through its slownesses, which keeps vertical traveltimes, bring the
central seafloor's $v_s$ within 10% of the truth's and stop that (Gate A of the day's plan);
which of the slow waves the check keeps turn $v_s$ away; and does the survey on the model the
published elastic inversions use, Poisson's ratio capped at 0.25 [@kohn2012; @jeong2012;
@cao2022], move $v_s$ towards the truth below 750 m (2026-11-23, "Marmousi2 in the
literature": if so, the soft seabed is what separates us from them).

**Method.**

- *The slowness start* (`vibe-rations extrude --smooth 250 --slowness`;
  `examples/marmousi2/convert.sh`'s `25m-*-slowness`). The solid nodes' $1/v_p$ and $1/v_s$
  are smoothed (the same Gaussian, $\sigma$ = 250 m, over the solid nodes) and inverted
  back: harmonic means instead of arithmetic ones, so a thin slow layer over faster rock
  doesn't come out fast. Density is smoothed as before. Gate A (`seafloor_speeds_by_start`):
  the harmonic mean of $v_s$ over the 250 m below the seafloor within 10% of the truth's on
  the central part.
- *The split* (`central_split_by_check`). The central gradient at the smooth start
  (`iterations = 0`), split as `misfit_by_mute` split it by the line, now by the check's
  mutes at 1.2 Hz (`phase_mutes`, the slow waves' line at 616 m/s): everything; what the
  check keeps; the same with the sides it passes whole muted too ("whole sides muted"); the
  check with every side's spare capped at 300 m ("within 300 m"); the plain line. The
  differences between sets are the gradients of the misfit's parts the bigger set keeps and
  the smaller removes (`split_by_mutes`). For each, by depth band, the norm of
  $m_0\,\partial\chi/\partial m$ and the cosine of $-\nabla\chi$ with the true update, and the
  same divided by the illumination.
- *The hard-seabed control* (`extrude --max-poisson 0.25`; the parts `central-hard` and
  `west-hard`). $v_s$ is raised to $v_p\sqrt{(1 - 2\nu)/(2 - 2\nu)} = v_p/\sqrt3$ on each fine
  sample before the averaging onto the nodes, in the truth and (before smoothing) in the
  start alike. Five L2 iterations as `l2`, on both parts (`hard_l2`, `west_hard_l2`), and on
  the central part with the 600 m/s mute (`hard_muted_l2`, as `muted_l2`), each judged
  against its own (hard) truth.
- Everything ran on gauss, one study at a time (inversions 4,490–4,590 s, of which about
  830 s set-up and recording; the split 5,274 s; the check 451 s).

**Results: the slowness start.**

- *Gate A fails, narrowly.* Under the central seafloor the start's harmonic mean $v_s$ is
  462 m/s against the truth's 414 (+11.4%; the smooth start +18.2%), and the slow waves'
  delay over 1 km falls from 0.37 s on average (0.80 s at most) to 0.25 s (0.60). The west
  was already close: +2.7% against +4.0%, 0.06 s against 0.09 s. The check's line from it
  is 604 m/s in the centre and 676 in the west (616 and 690 from the smooth start), and at
  1.2 Hz it still cuts a side of every central shot (limits of 300–1,475 m) and two western
  sides (muted from 1,416 m on shot 1's right and 466 m on shot 3's left), the same two as
  from the smooth start.
- *L2 from it fits more and turns $v_s$ away more sharply, and shallower*: 53.2% of the
  start's misfit left (57.9% from the smooth start); error ratio and cosine by band:

| start | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|
| slownesses | $v_p$ | 0.940, +0.35 | 0.998, +0.08 | 0.997, +0.08 | 1.000, +0.04 | 1.002, −0.18 |
| | $v_s$ | 0.950, +0.32 | 1.147, −0.41 | 1.003, +0.04 | 0.997, +0.18 | 0.999, +0.20 |
| values (`l2`) | $v_p$ | 0.900, +0.44 | 0.994, +0.12 | 1.020, −0.15 | 1.001, −0.02 | 1.003, −0.24 |
| | $v_s$ | 0.973, +0.25 | 1.095, −0.15 | 1.070, −0.17 | 0.999, +0.04 | 0.999, +0.15 |

  The ratios are each against their own start's error, which is smaller for the slowness
  start, so they don't compare absolute errors; the cosines do compare directions. The
  wrong-way part has moved up into 750–1000 m and strengthened there (−0.41 against −0.15),
  and 1000–1500 m is now neutral. So a start that is less fast under the seafloor moves the
  problem rather than removing it. Since Gate A failed, the slowness start's check-muted runs
  were not run.

**Results: the split.** The central gradient at the smooth start (misfit 0.660; $v_x$ 76.7%,
$v_z$ 23.3%), norm and cosine (divided by the illumination: within 0.05 of these):

| kept | share of the misfit | $v_p$ 750–1000 m | $v_p$ 1000–1500 m | $v_s$ 750–1000 m | $v_s$ 1000–1500 m |
|---|---|---|---|---|---|
| everything | 100% | 1.79e-3, +0.04 | 9.43e-4, −0.16 | 9.53e-3, −0.10 | 5.72e-3, −0.19 |
| the check's mutes | 49.8% | 1.36e-3, +0.26 | 4.52e-4, −0.03 | 4.03e-3, −0.02 | 1.43e-3, −0.11 |
| … and whole sides muted | 36.7% | 1.30e-3, +0.32 | 4.03e-4, +0.01 | 2.02e-3, +0.08 | 5.43e-4, −0.09 |
| … spares capped at 300 m | 36.1% | 1.30e-3, +0.32 | 4.07e-4, +0.01 | 2.15e-3, +0.07 | 5.75e-4, −0.09 |
| the line | 34.3% | 1.30e-3, +0.31 | 3.83e-4, +0.02 | 1.46e-3, +0.09 | 5.09e-4, −0.09 |
| check less whole sides muted | 13.1% | 3.93e-4, −0.16 | 1.89e-4, −0.08 | 2.85e-3, −0.08 | 1.11e-3, −0.10 |
| check less 300 m cap | 13.6% | 3.93e-4, −0.16 | 1.85e-4, −0.08 | 2.75e-3, −0.07 | 1.07e-3, −0.10 |
| 300 m cap less the line | 1.9% | 2.80e-4, +0.05 | 1.45e-4, −0.04 | 1.56e-3, +0.01 | 4.25e-4, −0.01 |

- *What turns the model away is the slow waves beyond 300 m on the sides the check passes
  whole* (shot 1's left to 1.5 km, shots 0's left and 4's right to 500 m): 13% of the
  misfit, pointing away for $v_p$ and $v_s$ alike at 750–1500 m. Muting those sides, or
  capping every spare at 300 m, brings what the check keeps level with the line in every
  band (cosines within 0.03). The two ways differ by 0.6% of the misfit (the cut sides'
  spares beyond 300 m, up to 762 m, against the whole sides' first 300 m) and by at most
  0.01 in cosine.
- *The slow waves within 300 m are harmless*: the 1.9% the cap keeps and the line removes is
  neutral below 750 m (cosines within ±0.05).
- So the check passes, as within half a cycle at every frequency it tries, slow waves whose
  gradient still points the wrong way. A plausible reading, not tested: at 1.2 Hz a slow
  wave's sensitivity reaches a few hundred metres under the seafloor; it sees the start's
  sediments as too fast on average and asks for slower $v_s$ over its whole depth, including
  below 750 m, where the smooth start, averaging the soft sediments with the rock below, may
  already be too slow. That is a depth ambiguity, not cycle skipping, and no phase test
  can see it.

**Results: the hard seabed.** Five L2 iterations against the hard truth (the start's misfit
0.652 in the centre, 0.275 in the west; every step taken whole at the first trial):

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| central | 34.3% | $v_p$ | 0.870, +0.50 | 0.923, +0.39 | 1.012, +0.00 | 0.999, +0.04 | 1.004, −0.14 |
| | | $v_s$ | 0.815, +0.63 | 1.039, +0.26 | 1.014, +0.22 | 0.984, +0.18 | 0.995, +0.19 |
| central, muted | 57.2% | $v_p$ | 0.875, +0.49 | 0.922, +0.40 | 0.996, +0.10 | 1.000, +0.01 | 1.001, −0.04 |
| | | $v_s$ | 0.808, +0.59 | 0.945, +0.33 | 1.000, +0.09 | 0.994, +0.12 | 0.999, +0.09 |
| west | 22.6% | $v_p$ | 1.072, +0.03 | 1.057, +0.13 | 1.032, +0.19 | 1.010, −0.11 | 1.012, −0.45 |
| | | $v_s$ | 1.028, +0.31 | 1.523, +0.36 | 1.243, +0.38 | 1.005, +0.04 | 1.002, −0.05 |

- *Without the soft seabed, $v_s$ moves towards the truth at every depth in the centre*:
  cosines +0.26 and +0.22 below 750 m, against −0.15 and −0.17 on the real model, and L2
  fits more (34.3% left against 57.9%). The error ratios below 750 m are still a little
  above 1 (1.039, 1.014): the update points the right way but is too long for its alignment
  there. The mute helps on the hard model too (0.945 and 1.000), and costs nothing above
  750 m.
- *In the west the ratios below 750 m are large, 1.52 and 1.24, with positive cosines*
  (+0.36, +0.38): from $r^2 = 1 - 2s\cos\theta + s^2$, the update there is about 1.6 and 1.2
  times as long as the true update. The hard start's error there is probably small, which
  makes any misdirected update look large; not checked in absolute terms.
- So the answer to the literature entry's question is mostly yes: the soft seabed is what
  turns the central $v_s$ the wrong way below 750 m, and on the published model the same
  survey and inversion move it the right way, though not yet closer than the start below
  750 m without a mute.

**Decision.** Gate A failed and none of the day's runs meets G1 (a data-only start and mute
that keep central $v_s$ at 750–1500 m at or below 1.00 with the west within 0.01 of plain
L2), so Gate B says no whole-section run yet. Capping the spares at 300 m would reproduce the
line's gradient in the centre, but it is a fixed offset chosen here on the central part, and
in the west the slow waves beyond 300 m are what make L2 best; it isn't a recipe. The split
and the hard-seabed control point the same way: the trouble is a soft layer under the
seafloor whose error L2 spreads over the slow waves' whole depth. Next, layer stripping by
depth (Masoni et al. strip by offset and frequency instead [@masoni2016]): `[inversion]
fixed_below`, a new key, holds the model at and below a depth, so three L2 iterations with only the 250 m under
the seafloor free (`fixed_below = 750`) can take up the shallow error first, then five with
everything below 500 m free from that result (`shallow_first_l2`, `west_shallow_first_l2`,
`slowness_shallow_first_l2`; about two hours each on gauss). If the shallow pass absorbs the
error, the second should no longer push $v_s$ below 750 m away.

**Reproduce:** `examples/marmousi2/convert.sh` (writes the slowness and hard directories),
then `just in marmousi2-study <name>` for `seafloor_speeds_by_start` (12 s),
`slowness_phase_check` (7.5 minutes), `slowness_l2`, `hard_l2`, `west_hard_l2`,
`hard_muted_l2` (about 75 minutes each on gauss) and `central_split_by_check` (92 minutes);
`cargo test --release --lib section::`, `--test cli` and `--lib frees_only` for the new
options' tests.

## 2026-11-26 — Marmousi2: layer stripping by depth

**Question.** The previous entry read the central part's wrong-way $v_s$ update below 750 m as
L2 spreading the error of the too fast sediments under the seafloor over the slow waves' whole
depth. If the top 250 m under the seafloor is inverted first, alone, does it take up that
error, and does an inversion of everything from there then leave $v_s$ below 750 m alone
(G1: error ratio at most 1.00 at 750–1500 m in the centre, the west within 0.01 of plain
L2)?

**Method.** `[inversion] fixed_below` (new: the model is held at and below that depth, as
`fixed_above` holds it above): three L2 iterations with only 500–725 m free (`fixed_below =
750`, 10 of the 105 free depths, 37,620 unknowns), then five L2 iterations with everything
below 500 m free (395,010 unknowns) from that result, the misfit otherwise as `l2`
(`shallow_first`: `shallow_first_l2` and `west_shallow_first_l2` from the start smoothed over
250 m, `slowness_shallow_first_l2` from the one smoothed through its slownesses). Judged
after each part and, at the end, against the original start; the misfit reductions multiply
(the second part's is against its own start). On gauss, one at a time: 7,540–7,720 s each.
Masoni et al. strip by offset and frequency instead [@masoni2016]; this is the simplest
version by depth.

**Results.** Error ratio and cosine with the true update, against the original start, beside
five iterations of L2 alone (previous entries):

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| central, shallow 3 | 81.2% | $v_p$ | 0.936, +0.42 | 1 | 1 | 1 | 1 |
| | | $v_s$ | 0.990, +0.15 | 1 | 1 | 1 | 1 |
| central, shallow 3 then all 5 | 54.4% | $v_p$ | 0.891, +0.45 | 0.988, +0.16 | 1.018, −0.13 | 1.001, −0.02 | 1.003, −0.24 |
| | | $v_s$ | 0.975, +0.26 | 1.092, −0.17 | 1.066, −0.16 | 0.999, +0.06 | 0.999, +0.15 |
| central, L2 5 | 57.9% | $v_p$ | 0.900, +0.44 | 0.994, +0.12 | 1.020, −0.15 | 1.001, −0.02 | 1.003, −0.24 |
| | | $v_s$ | 0.973, +0.25 | 1.095, −0.15 | 1.070, −0.17 | 0.999, +0.04 | 0.999, +0.15 |
| west, shallow 3 | 45.5% | $v_p$ | 1.038, +0.06 | 1 | 1 | 1 | 1 |
| | | $v_s$ | 0.793, +0.65 | 1 | 1 | 1 | 1 |
| west, shallow 3 then all 5 | 11.0% | $v_p$ | 1.474, +0.04 | 1.133, +0.21 | 1.022, +0.21 | 0.998, +0.07 | 1.008, −0.33 |
| | | $v_s$ | 0.689, +0.73 | 1.070, +0.38 | 0.927, +0.38 | 0.999, +0.06 | 0.997, +0.29 |
| west, L2 5 | 17.3% | $v_p$ | 1.227, +0.05 | 0.988, +0.26 | 0.986, +0.19 | 0.999, +0.06 | 1.004, −0.33 |
| | | $v_s$ | 0.714, +0.70 | 1.018, +0.31 | 0.935, +0.36 | 1.000, +0.05 | 0.998, +0.28 |
| slowness start, shallow 3 | 81.0% | $v_p$ | 0.964, +0.33 | 1 | 1 | 1 | 1 |
| | | $v_s$ | 0.972, +0.24 | 1 | 1 | 1 | 1 |
| slowness start, shallow 3 then all 5 | 40.8% | $v_p$ | 0.931, +0.37 | 0.993, +0.13 | 0.995, +0.10 | 0.999, +0.05 | 1.002, −0.19 |
| | | $v_s$ | 0.936, +0.38 | 1.195, −0.40 | 1.003, +0.07 | 0.996, +0.17 | 0.999, +0.21 |
| slowness start, L2 5 | 53.2% | $v_p$ | 0.940, +0.35 | 0.998, +0.08 | 0.997, +0.08 | 1.000, +0.04 | 1.002, −0.18 |
| | | $v_s$ | 0.950, +0.32 | 1.147, −0.41 | 1.003, +0.04 | 0.997, +0.18 | 0.999, +0.20 |

- *In the centre the shallow part alone barely moves $v_s$* (0.990, cosine +0.15: an update a
  tenth to a fifth as long as the true one), though it fits a fifth of the misfit, mostly
  through $v_p$ (0.936). From the slowness start likewise (0.972). So inverted alone, the
  250 m under the seafloor doesn't take up its own $v_s$ error from these data.
- *The full inversion afterwards ends where L2 alone does*: within 0.01 of `l2` in every band
  in the centre ($v_s$ 1.092 and 1.066 below 750 m, against 1.095 and 1.070), with three more
  iterations and 54.4% of the misfit left against 57.9%. From the slowness start it turns
  $v_s$ at 750–1000 m further away (1.195 against 1.147).
- *In the west, where the shallow part alone does recover $v_s$* (0.793, +0.65), the result
  is mixed: $v_s$ better at the top and at 1000–1500 m (0.689, 0.927 against 0.714, 0.935) but
  worse at 750–1000 m (1.070 against 1.018), $v_p$ much worse above 1 km (1.474, 1.133
  against 1.227, 0.988), with 11.0% of the misfit left against 17.3%.

**Decision.** Layer stripping by depth fails G1 on both counts and is not the recipe: it
changes nothing in the centre and costs the west $v_p$. It also qualifies the previous
entry's reading. The test assumed that the shallow part, held alone, would take up its own
error; in the centre it doesn't (0.990), so the deeper update isn't simply the shallow error
put in the wrong place, which a depth constraint could correct. Where the start predicts the
slow waves within half a cycle (the west), the shallow part alone does recover its $v_s$.
That points back to the start: in the centre the data can't fix the sediments' $v_s$ from this start, with or without
depth constraints, and without the soft sediments (the hard-seabed control) the same
inversion moves the right way. The whole section stays unrun. Next, a better shallow start
from the data (the slow waves' dispersion inverted for $v_s$ under the seafloor, the
literature note's "Scholte-wave dispersion first"), or the soft-seabed remedies of the
literature (staging $v_p$ before $v_s$, $v_z$ before $v_x$); the plan's step 8 meanwhile.

**Reproduce:** `just in marmousi2-study shallow_first_l2` (and `west_shallow_first_l2`,
`slowness_shallow_first_l2`; about 2.1 hours each on gauss), after `convert.sh`;
`cargo test --release --lib frees_only` for `fixed_below`.

## 2026-11-27 — Rebuilding inside a surface

**Question.** Aaker et al. [@aaker2020gji] rebuild the forward wavefield inside a closed
surface one cell wide by injecting the particle velocities and tractions recorded on it: six
values per surface node and step, the velocity–stress form of Mittet's Kirchhoff-integral
reconstruction [@mittet1994], equivalent to Vasmel and Robertsson's multiple point sources
[@vasmel2016]. The band (2026-11-20) saves about $6L$ values per face node instead, so that
each step can be undone exactly. How do the two compare in the rebuilt field's and the
gradient's accuracy, in memory and in time? Aaker et al. name the surface's corners as the
largest error and warn against placing it near a fluid–solid contact.

**Method** (`src/surface.rs`, `Strategy::Surface`, `gradient --surface [--inset N]
[--segment N]`). *The sources, discretely.* The field truncated to the box $\Omega$, $w = Xu$
with $X$ the box's indicator ($\frac12$ on its faces), satisfies the solver's own equations
plus the commutators of $X$ with the derivatives, $B\,[X, D]\,\sigma$ and $C\,[X, D]\,v$,
which live only around the faces. In the continuum they are a force
$\mathbf n \cdot \sigma\,\delta_{\partial\Omega}$ and a stress source
$c : (\mathbf v \otimes \mathbf n)\,\delta_{\partial\Omega}$, which need only $\mathbf v$ and
$\mathbf n \cdot \sigma$ on the surface. On the grid the commutator of an order-$2L$ stencil
spreads over $2L$ nodes across the face, so the one-node surface stands in for it: each
recorded value is read onto the face's node plane with the stencil's own interpolation along
the normal (`Solver::stagger_weights`; each field keeps its own lattice along the face) and
spread back with its transpose, as Aaker et al. shift values with interpolators of the
stencil's length and optimisation. Each value's share is the product of the masks along the
three axes, so edges take $\frac14$ and corners $\frac18$ of a node-lattice value without
special cases. At second order the commutator has exactly this support, so the rebuild is
exact; at higher orders it leaks. *Time reversal.* With $\tilde v = v$ and
$\tilde\sigma = -\sigma$, a forward step of $(\tilde v, \tilde\sigma)$ undoes a step of
$(v, \sigma)$, if the sources are withdrawn (forces) or added (moments) instead, so the
rebuild runs the solver's ordinary step, layers, sponge and mirrors included; what leaks out
of $\Omega$ the layers absorb. Record $R_n$ is the state before forward step $n$: the
reversed step for $n$ takes its forces from $R_n$'s stresses and its stress sources (for step
$n - 1$'s stress update) from $R_n$'s velocities. A segment starts from its end state,
exact, truncated to $\Omega$, with the CPML memory cleared and a lone stress update, so it
needs $k + 1$ records. The physical sources are truncated by the same mask. *Along a free
surface* the box is open at the top: the mirrors carry the truncated field as they carry the
whole one, and on the surface plane the stress sources use the plane-stress moduli.
*Placement.* The surface sits at least $L$ nodes inside the layers (`--inset`, by default
$L$), so that nothing it injects reaches them; the gradient means something only $L + 1$
nodes inside it (`Bounds::region`), where the strain rates and material averages read
nothing on or outside the faces, so the inset and $L + 1$ nodes more (at least $2L + 1$)
inside each absorbing side are lost to it; and
the sources must sit well inside (a force two nodes from a face gave errors of 0.3). The
memory plan counts the records and operators exactly
(`counts_what_a_rebuilding_gradient_run_allocates`).

**Results: second order is exact** (`gradient::tests::surface_gradients_approach_the_replay`;
a $44 \times 40 \times 40$ grid, 10 m, two layers, a sphere, a force and an explosion at
18 Hz, 0.25 s). The largest difference from the replay's gradient, inside the region,
relative to each parameter's largest value: order 2 with Taylor coefficients
$4.5 \times 10^{-8}$–$1.4 \times 10^{-7}$, along a free surface and with layers all round,
default segments or the whole run: round-off, which checks the masks, the signs, the time
pairing, the sources' truncation and the free surface. Order 4 (optimised):
$3.4 \times 10^{-4}$–$1.6 \times 10^{-3}$; order 8: $1.1$–$4.0 \times 10^{-3}$ along a free
surface, $4.5 \times 10^{-4}$–$1.5 \times 10^{-3}$ all round.

**Results: the rebuilt field** (`just drift surface`, `studies/reconstruction.rs`; a
$64 \times 56 \times 48$ grid, 10 m, 8-node layers, two layers, a sphere, a force and an
explosion at 14 Hz, `optimised_for = 4`). The largest difference from the run it retraces,
at nodes one or more inside the faces, relative to each array's peak over the run, after
stepping back the given number of steps from the end. By run length (order 8, $C = 0.85$,
free surface, 2,926 steps):

| Steps back | 1 | 10 | 100 | 300 | 1000 | 2000 | 2926 |
|---|---|---|---|---|---|---|---|
| Band | $5.4 \times 10^{-12}$ | $5.4 \times 10^{-12}$ | $8.7 \times 10^{-12}$ | $1.5 \times 10^{-11}$ | $2.7 \times 10^{-11}$ | $8.3 \times 10^{-11}$ | $4.4 \times 10^{-7}$ |
| Surface | $1.1 \times 10^{-6}$ | $1.1 \times 10^{-6}$ | $6.7 \times 10^{-7}$ | $8.2 \times 10^{-7}$ | $6.2 \times 10^{-7}$ | $1.4 \times 10^{-5}$ | $2.5 \times 10^{-4}$ |

The largest over the whole rebuild: band $4.5 \times 10^{-7}$, surface $6.2 \times 10^{-3}$.
By forward step, with the field's own level:

| Step | 2000 | 1000 | 500 | 300 | 200 | 150 | 100 | 50 | 0 |
|---|---|---|---|---|---|---|---|---|---|
| Surface | $9.0 \times 10^{-7}$ | $1.2 \times 10^{-5}$ | $1.8 \times 10^{-4}$ | $4.3 \times 10^{-3}$ | $4.7 \times 10^{-3}$ | $1.5 \times 10^{-3}$ | $5.5 \times 10^{-4}$ | $3.0 \times 10^{-4}$ | $2.5 \times 10^{-4}$ |
| Field | $1.1 \times 10^{-5}$ | $1.4 \times 10^{-4}$ | $4.3 \times 10^{-3}$ | $6.9 \times 10^{-2}$ | $0.14$ | $0.13$ | $0.84$ | $0.29$ | 0 |

From step 300 on, while the field crosses the faces, the error is 3–9% of the field's level
at that step: what the surface leaks is a share of what crosses it, not round-off. Earlier,
with the field still around the sources, what is left of it is $2.5$–$5.5 \times 10^{-4}$,
since the leakage leaves through the layers. By how far
inside the surface the nodes lie, all the way back: $6.2 \times 10^{-3}$ (one node or more),
$1.4 \times 10^{-3}$ (two), $4.6 \times 10^{-4}$ (four), $3.1 \times 10^{-4}$ (six),
$2.7 \times 10^{-4}$ (nine). By order, 1.2 s, all the way back (band; surface; values a step):
order 4 $5.6 \times 10^{-7}$, $3.3 \times 10^{-3}$, 45,200; 8 $8.7 \times 10^{-7}$,
$6.4 \times 10^{-3}$, 38,064; 12 $9.1 \times 10^{-7}$, $7.9 \times 10^{-3}$, 31,504; 16
$6.4 \times 10^{-7}$, $9.1 \times 10^{-3}$, 25,520 (the box shrinks as the layers' inset
grows). Higher orders leak more, as the commutator the surface stands in for widens. At order
8, the surface six and eight nodes in from the layers rather than four: $6.7 \times 10^{-3}$
and $7.4 \times 10^{-3}$, no better. By the wavelets' frequency, order 8, 1.2 s
(`surface_drift_with_frequency`): 14, 10 and 7 Hz, 3.1, 4.4 and 6.3 points per S wavelength
at $2.5 f_0$, give $6.4$, $6.2$ and $5.2 \times 10^{-3}$ all the way back (the band
$0.9$–$1.7 \times 10^{-6}$). So the leak is not a dispersion error, which would fall fast as
the waves are better sampled: it is the shape of what is injected, one plane read and spread
with interpolation weights, against the commutator's own shape over $2L$ nodes, wrong by a
fixed share of the field at the face whatever its wavelength, and most of it stays within a
few nodes of the faces. By boundary, order 8, 976 steps (100 and 300 steps
back, then all the way; the band all the way):

| Boundary | 100 | 300 | All the way | Band |
|---|---|---|---|---|
| Layers, free surface | $1.6 \times 10^{-5}$ | $7.3 \times 10^{-5}$ | $6.4 \times 10^{-3}$ | $8.7 \times 10^{-7}$ |
| Layers all round | $1.8 \times 10^{-7}$ | $3.4 \times 10^{-7}$ | $4.8 \times 10^{-3}$ | $9.8 \times 10^{-7}$ |
| Rigid walls, free surface | $4.5 \times 10^{-3}$ | $4.9 \times 10^{-3}$ | $6.9 \times 10^{-3}$ | $1.1 \times 10^{-6}$ |
| Layers, 60 m of water at the surface | $5.6 \times 10^{-6}$ | $2.5 \times 10^{-5}$ | $1.2 \times 10^{-2}$ | $2.5 \times 10^{-6}$ |
| All round, seabed 60 m (top face 6 nodes below it, in rock) | $1.1 \times 10^{-6}$ | $8.2 \times 10^{-6}$ | $5.0 \times 10^{-3}$ | $7.3 \times 10^{-7}$ |
| All round, seabed 120 m (on the top face) | $3.3 \times 10^{-6}$ | $6.2 \times 10^{-6}$ | $8.9 \times 10^{-3}$ | $1.2 \times 10^{-6}$ |
| All round, seabed 150 m (top face 3 nodes above it, in water) | $7.2 \times 10^{-4}$ | $8.0 \times 10^{-4}$ | $4.8 \times 10^{-3}$ | $1.3 \times 10^{-6}$ |
| All round, seabed 200 m (top face 8 nodes above it, in water) | $1.2 \times 10^{-3}$ | $2.0 \times 10^{-3}$ | $7.8 \times 10^{-3}$ | $3.4 \times 10^{-6}$ |

(With layers all round the force was moved down to 260 m, 14 nodes below the top face; the
first run, with it two nodes from the face, gave $2.5 \times 10^{-2}$.) Closing the top adds
four edges and four corners and changes little, so with the masks' shares the corners are
not the main error here. With rigid walls the leakage comes back: the late error is
$4.5 \times 10^{-3}$ instead of $1.6 \times 10^{-5}$, so the method needs absorbing layers
around the surface. Water: with the seabed crossing the side faces (water at the top under
the free surface) the worst error doubles; with the top face on the seabed it is the largest
measured; with the top face in the water, the late field (100–300 steps back) is
$10^{-3}$, thousands of times the solid's; with the face in rock six nodes below the seabed, no
different from no water. Aaker et al.'s advice holds: keep the faces in the solid, clear of
the seabed.

**Results: the gradient.** The rebuilt gradients against the replay's at the 20,460 nodes of
the region (order 8, free surface), with the memory and time of each (4 cores):

| | 976 steps | | | | | 2,926 steps | | | | |
|---|---|---|---|---|---|---|---|---|---|---|
| | $v_p$ | $v_s$ | $\rho$ | memory | time | $v_p$ | $v_s$ | $\rho$ | memory | time |
| Checkpoints | | | | 447 MiB | 13.0 s | | | | 725 MiB | 38.4 s |
| Band, default segments (122; 209) | $1.5 \times 10^{-7}$ | $1.4 \times 10^{-7}$ | $1.7 \times 10^{-7}$ | 264 MiB | 15.4 s | $3.7 \times 10^{-8}$ | $1.2 \times 10^{-7}$ | $4.6 \times 10^{-8}$ | 411 MiB | 44.3 s |
| Band, the whole run | $1.3 \times 10^{-7}$ | $8.0 \times 10^{-7}$ | $4.6 \times 10^{-7}$ | 939 MiB | 13.3 s | $1.4 \times 10^{-7}$ | $8.5 \times 10^{-7}$ | $4.6 \times 10^{-7}$ | 2.60 GiB | 38.0 s |
| Surface, default segments (244; 488) | $4.0 \times 10^{-4}$ | $2.3 \times 10^{-3}$ | $1.7 \times 10^{-3}$ | 146 MiB | 15.8 s | $2.8 \times 10^{-4}$ | $4.2 \times 10^{-4}$ | $2.8 \times 10^{-4}$ | 205 MiB | 46.6 s |
| Surface, the whole run | $2.8 \times 10^{-4}$ | $4.2 \times 10^{-4}$ | $2.8 \times 10^{-4}$ | 218 MiB | 13.2 s | $2.8 \times 10^{-4}$ | $4.2 \times 10^{-4}$ | $2.8 \times 10^{-4}$ | 501 MiB | 38.2 s |

(Times from the first of two runs; the second was 5–20% slower throughout, with the same
differences.) With 60 m of water at the top, inside the box, which is open there, and its
sides crossing the seabed (976 steps): the band $9.9 \times 10^{-8}$–$1.1 \times 10^{-7}$ in
default segments and $1.8$–$7.8 \times 10^{-7}$ for the whole run; the surface
$1.6$–$2.6 \times 10^{-3}$ and $2.2$–$9.9 \times 10^{-4}$, up to four times the solid
model's.

The surface's gradient is $3 \times 10^{-4}$–$2 \times 10^{-3}$ off, a thousand times the
band's; shorter segments make it worse, not better as for the band, since each starts from
its end truncated while the field may be loud at the faces. On `examples/layered.toml` (the
2026-11-20 entry's test: the upper crust's $v_s$ lowered from 2600 to 2500 m/s; 1,666 steps;
16-node layers, so the surface at nodes 20 and 108 across and 60 down, and the region nodes
25–103 across and 0–55 down), on the container's 4 cores, with the plan's peak and the
process's largest resident set:

| Strategy | Memory | Resident | Time | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|
| Checkpoints, every 71 | 3.66 GiB | 3.70 GiB | 128.8 s | | | |
| Band, segments of 209 | 1.70 GiB | 1.74 GiB | 148.0 s | $4.4 \times 10^{-6}$ | $1.2 \times 10^{-6}$ | $1.0 \times 10^{-6}$ |
| Band, the whole run | 5.85 GiB | 5.83 GiB | 127.1 s | $3.2 \times 10^{-6}$ | $9.3 \times 10^{-7}$ | $7.5 \times 10^{-7}$ |
| Surface, segments of 417 | 1.00 GiB | 1.04 GiB | 164.3 s | $1.0 \times 10^{-4}$ | $2.4 \times 10^{-5}$ | $2.2 \times 10^{-5}$ |
| Surface, the whole run | 1.59 GiB | 1.57 GiB | 159.4 s | $2.9 \times 10^{-5}$ | $8.1 \times 10^{-6}$ | $4.8 \times 10^{-6}$ |

The last three columns are the largest difference from the replay's gradient in the region,
relative to its largest value there (the band's are the same over all its nodes; the
surface's, over all of them, $8.2 \times 10^{-2}$ for $v_p$, since near and outside the faces
it means nothing). The misfits agree to every printed digit. A surface record is 176,266
values against the band's 862,968, a fifth, and the surface's gradient needs 41% less memory
than the band's with segments; but the solvers and the correlation sums, which neither
changes, are most of it. Here the surface is 6–23 times the band's error, far less than on
the small model. Not because its waves are better sampled, which the frequency study rules
out; the small model's sources sit 13–14 nodes from the faces, this one's 20–44, but what sets
the difference is not settled. It
is the slowest: its rebuild is an ordinary step, CPML included, which the band's step back
skips (the layers hold 55% of these nodes), and the injection runs on one thread; 24–28%
over checkpoints against the band's $-1$ to $+15$%. On the same model grown to
$1001 \times 1001 \times 401$ nodes (`memory --gradient`): checkpoints 803 GiB, the band 247
GiB in segments and 478 GiB for the whole run, the surface 174 and 204 GiB.

**Decision.** Keep the band as the inversion's reconstruction; offer the surface as
`gradient --surface`, for comparisons, and not to `invert`. The surface saves memory (a
gradient run needs 41% less than with the band on `examples/layered.toml`, 30% less on a
grid 300 times larger), but its
error is the injection's shape, not round-off: $10^{-5}$–$10^{-3}$ of the gradient's largest
value against the band's $10^{-7}$–$10^{-6}$, growing with the order, largest within a few
nodes of the faces and near a seabed, and the same at any sampling. It is also slower than
the band (its rebuild runs the layers) and constrains the survey: the gradient is lost over
the inset and $L + 1$ nodes more (at least $2L + 1$) inside every absorbing side, the
sources must sit well inside, and the faces must stay in rock clear of the seabed, which a
marine survey can't arrange: along a free surface its sides cross the water and the seabed
(which doubled the error here), and a top face under the seabed would lose the sediments
there, where Marmousi2's gradient is largest. The Marmousi2 configurations, 41 nodes across
with 16-node layers, leave 9 nodes inside, too few for a surface at all. Made exact, the
surface would need everything the stencil reads across each face, $L$ planes deep, which is
what the band records (about $6L$ values per face node): in this scheme the band is the
exact version of the method, and the one-node surface its approximation at a quarter to a
fifth of the records.

**Reproduce:** `just drift surface` (the field and the gradient study); `cargo test --release
--lib surface` (second order); `just memory <config> --gradient --surface [--segment 100000]`;
for `examples/layered.toml`, as in the 2026-11-20 entry, `just run examples/layered.toml
--out out/surface/layered/observed`, then `just gradient guess.toml
out/surface/layered/observed [--reconstruct | --surface] [--segment 100000]` with `guess.toml`
the example with the upper crust's `vs = 2500.0`, and compare the `grad_*.npy` inside the
region.

## 2026-11-27 — The Hessian: its diagonal as a preconditioner, and exact products

**Question.** The maintainer's notes on Hessian kernels (after Fichtner and Trampert
[@fichtner2011hessian] and Fichtner's book [@fichtner2011]) suggest two things for the
inversion: (1) the Gauss–Newton Hessian's diagonal, per parameter and with both the source's
and the receivers' sides in it, as a preconditioner in place of the source-side illumination;
(2) exact Hessian–vector products, the second-order terms included, for Newton-type steps
[@metivier2013] and for resolution analysis. Does (1) help on the sphere survey, and can (2)
be made exact for the discrete run, as the gradient is?

**The Hessian probed** (`studies/hessian_study.rs`, no solver change). On the sphere survey's
own data (zero residual, so $H = J^T W J$), Hessian rows from central differences of the exact
gradient extrapolated in the step, for Gaussian bumps ($\sigma = 10$ m) of $v_p$, $v_s$ and
$\rho$ at the sphere's centre: the 3 × 3 block they span is symmetric to $1.3 \times 10^{-4}$;
$v_s$ and $\rho$ correlate $+0.77$, $v_p$ and $v_s$ $-0.22$, $v_p$ and $\rho$ $+0.06$; a $v_p$
bump's row lands 2.1 times as much on $v_s$ and 2.7 times on $\rho$ as on $v_p$; the rows'
centroids sit 20–30 m above the bump (towards the sources and receivers). The diagonal per
parameter from 16 random adjoint sources (below) is unbiased within its noise at the bump's
centre (±35% per node), and from 60 to 170 m depth it falls about 940-fold for $v_s$, 600 for
$\rho$ and 28 for $v_p$, while the source-side illumination falls 6.5-fold.

**The diagonal from probes** (`Misfit::probe`, `Inversion::gauss_newton_diagonal`). For L2,
$\chi = \frac12 \lVert \sqrt W F M (s - d) \rVert^2$ with $F$ the zero-phase filter, $M$ the
mutes and $W$ the balancing weights, so an adjoint source $z = (FM)^T \sqrt W \xi$ with
independent signs $\xi$ gives $E[(J^T z)^2] = \operatorname{diag}(J^T (FM)^T W FM J)$, the
Gauss–Newton diagonal exactly in expectation [@bekas2007]; the shots' draws are independent,
so one gradient run per shot and probe. A node's estimate scatters by about
$\sqrt{2/\text{probes}}$ of its value, so it can be smoothed within each parameter's free
nodes (`hessian_smoothing`, a Gaussian's $\sigma$ in metres, normalised by the smoothed
indicator so the region's edges keep their level). It replaces the illumination in the
preconditioner, $P = w_c / (e / e_{\max} + \text{water level})$, with $e_{\max}$ the largest
over all parameters, so the diagonal also sets the parameters' shares, or per parameter with
`hessian_balance = true`, so only its shape differs from the illumination's. It holds the
receivers' side already, so `receiver_runs` is refused with it. A unit test checks that
probes sending one sample each sum to the diagonal exactly and that their covariance is the
L2 Hessian in the samples (to $10^{-5}$ with random signs).

*On the sphere survey* (36 × 32 × 26 nodes at 10 m, two surface-near forces at 12 Hz, three
lines of three-component receivers on the surface, the top 60 m fixed, five L-BFGS
iterations; `just study gauss_newton_diagonal`), the error left in the sphere, relative to
its anomaly:

| Case | Preconditioner | L2 left | $v_s$ | $v_p$ | $\rho$ |
|---|---|---|---|---|---|
| $v_s$, $\rho$, $v_p$, denser core | illumination | 6.6% | 85.4% | 100.3% | 79.8% |
| | 8 probes | 7.4% | 101.2% | 106.7% | 86.9% |
| | 8 probes, 10 m | 7.5% | 102.4% | 108.5% | 89.0% |
| | 8 probes, 20 m | 7.2% | 99.9% | 108.3% | 89.2% |
| | 16 probes, 10 m | 7.8% | 103.1% | 107.8% | 89.7% |
| | 8 probes, 10 m, water level $10^{-2}$ | 5.6% | 95.4% | 103.9% | 78.6% |
| | 8 probes, 10 m, balanced | 6.5% | 102.3% | 100.6% | 87.3% |
| $v_p$, $v_s$ | illumination | 6.7% | 83.3% | 100.8% | |
| | 8 probes, 10 m | 9.2% | 99.9% | 114.4% | |
| | 8 probes, 10 m, balanced | 8.8% | 96.4% | 101.9% | |
| $v_p$, $v_s$, nothing fixed | sources' side | 14.1% | 92.6% | 100.5% | |
| | both sides, 8 receiver runs | 9.7% | 89.0% | 100.6% | |
| | 8 probes, 10 m | 5.9% | 91.1% | 103.4% | |

The diagonal is worse than the illumination in every case with the top fixed. Unbalanced, it
gives $v_p$, which the data barely constrain, a large share (its diagonal falls 28-fold with
depth against $v_s$'s 940), which turns into cross-talk ($v_p$ error above 100%), as the
equalised classes did in an earlier trial ("Scaling the parameters"). Balanced, $v_p$ is back
where the illumination leaves it, but $v_s$ still isn't recovered: the diagonal's shape,
falling hundreds of times faster with depth than the illumination, pushes the updates to the
sphere's deep side and below, where the misfit is barely sensitive. The number of probes and
the smoothing change little, so the noise isn't the cause; a higher water level, closer to
the illumination's flatness, helps. With nothing fixed it lowers the misfit most (5.9%
against 9.7% for both sides of the illumination) without recovering the sphere better.

**The Born run** (`src/born.rs`). The tangent-linear model of the discrete run: a second
solver beside the forward one, stepped by the solver's own step with the forward run's
velocity change and strain rate as sources, $(\delta B / B)(v^{n+\frac12} - v^{n-\frac12})$
and $\delta M\, e^{n+\frac12}$, through the forward-differentiated material averaging
(arithmetic for $\rho$, harmonic for $\mu$, the plane-stress moduli on the free surface). Its
sources are the gradient's correlations untransposed, so it is the gradient's exact
transpose. Against central differences of the traces (extrapolated, $\Delta t$ and the layers
held), for random changes of $v_p$, $v_s$ or $\rho$ at every node outside the layers, the
largest component's error is $3.5 \times 10^{-5}$, $1.1 \times 10^{-5}$, $8.1 \times 10^{-5}$
at order 4, $4.3 \times 10^{-5}$, $1.1 \times 10^{-5}$, $8.6 \times 10^{-5}$ at order 8, and
$6.3 \times 10^{-5}$, $3.0 \times 10^{-5}$, $1.6 \times 10^{-4}$ with rigid walls and water;
$\langle J \delta m, r \rangle = \langle \delta m, J^T r \rangle$ to $\le 1.6 \times 10^{-7}$
(`the_born_run_is_the_derivative_and_the_gradient_its_transpose`).

**Gauss–Newton products** (`Inversion::gauss_newton_product`): a Born run, its traces
weighed by the misfit's Hessian in the samples (`Misfit::gauss_newton_source`,
$(FM)^T W FM$, L2 only), and a gradient run driven by them. Unit vectors give the diagonal the
unit probes give, to $10^{-8}$ of its largest entry; against differences of the gradient at
zero residual, entries agree to $1.4 \times 10^{-5}$–$1.7 \times 10^{-4}$ and columns to
$1.5 \times 10^{-5}$–$5.5 \times 10^{-4}$. Products are symmetric to $1.5 \times 10^{-6}$ with
the forward wavefield replayed; rebuilt backwards, its drift near the source puts them
$1.4 \times 10^{-5}$ off ($2.3 \times 10^{-3}$ with the time error kept at $C = 0.3$), so
Hessian work replays checkpoints.

**Full products** (`src/hessian.rs`, `Inversion::hessian_product`). The gradient is
$g = T\,S(u, \tilde u)$, sums bilinear in the forward and adjoint wavefields taken to the nodes
by factors $T$ that depend on the model only through the free surface's plane-stress moduli
and the shear moduli's harmonic means, so
$H \delta m = T\,S(\delta u, \tilde u) + T\,S(u, \delta\tilde u) + \delta T\,S(u, \tilde u)$
(forward over reverse; Fichtner and Trampert's second-order adjoints, discretely). $\delta u$
is the Born run; $\delta\tilde u$ is a second adjoint run driven by the residuals' change (the
Gauss–Newton source of the Born traces) and by the adjoint wavefield scattered by the
material's change, as the Born run scatters the forward one: $(\delta B / B)$ times the
adjoint velocities' change over each step and $\delta M (\tilde\varepsilon^n -
\tilde\varepsilon^{n+1})$, the adjoint strain's, plus $\delta M \tilde\varepsilon^N$ at its
start. The residuals enter through the material too ($B$ for velocity, $M$ for pressure), and
these differences include what they added, so that is taken in. The conversion to $v_p$,
$v_s$, $\rho$ adds its own change applied to the gradient. The forward and Born runs are
replayed together from checkpoints; four runs per shot, and the gradient that comes with it
is `gradient`'s bit for bit. Against central differences of the balanced L2 gradient, at the
gradient checks' guessed sphere against data from another, every node outside the layers
changed (`the_hessian_product_is_the_gradients_derivative`):

| Model | Change of | Against the differences (extrapolated) | Gauss–Newton apart |
|---|---|---|---|
| order 8, free surface, two layers, sphere | $v_p$ | $1.6 \times 10^{-5}$ | $4.4 \times 10^{-2}$ |
| | $v_s$ | $3.6 \times 10^{-6}$ | $1.7 \times 10^{-2}$ |
| | $\rho$ | $1.8 \times 10^{-5}$ | $1.5 \times 10^{-2}$ |
| rigid walls, water, uneven spacing | $v_p$ | $9.5 \times 10^{-6}$ | $1.6 \times 10^{-2}$ |
| | $v_s$ | $8.2 \times 10^{-6}$ | $2.5 \times 10^{-2}$ |
| | $\rho$ | $6.3 \times 10^{-5}$ | $2.5 \times 10^{-2}$ |

(the largest of the three parameters' errors, relative to its size). The plain differences
are $7 \times 10^{-4}$–$5 \times 10^{-3}$ off at $h = 1.6 \times 10^{-2}$ and four times less at
$h/2$: the step's $h^2$. So the second-order terms are right to a few $10^{-3}$ of their size
or better. In the inversion's unknowns, at zero residual the full and Gauss–Newton products
are the same bit for bit; from a start 5% slow in $v_s$ and 3% light, $u^T H v$ and
$v^T H u$ agree to $1.3 \times 10^{-8}$ and $Hu$ is $1.9 \times 10^{-2}$ from $J^T W J u$.

**Against Stokes's full space** (`gauss_newton_products_against_born` in
`studies/analytic_inversion.rs`, 6 minutes). The Jacobian of the 2026-11-24 entry, built from
Stokes's solution for 125 trilinear hats of $v_s$ around the target, gives $J^T J c$; the
inversion's Gauss–Newton product of the hats' nodal values, taken back to the hats
($P^T H P c$), against it, for the truth's Gaussian, the centre's hat and two random sets:
$1.6 \times 10^{-5}$ to $2.8 \times 10^{-5}$ with $J$ sampling the model as the grid does
(the quadratic forms $c^T P^T H P c$ to $10^{-6}$–$2.5 \times 10^{-5}$), and 1.3–3.3% against
the continuous Born integral's ($J$ by the nodes' quadrature), about twice what that sampling
moves the Born data (0.83%). So in a full space the product is the analytic one to the
wavefields' error, and what is left is how the grid samples the model.

**Against Lamb's problem** (`hessian_against_lambs_problem` in `studies/accuracy.rs`, `just
accuracy hessian_against_lambs_problem`, 20 minutes; since 2026-12-22 the report's experiment
`verification/lamb-hessian`). The survey of "The free surface against
Lamb's problem" (a vertical force on a Poisson solid, $v_z$ on the surface 150–330 m away),
with the half-space's speeds ($v_p$ and $v_s$ together, so it stays a Poisson solid) and its
density changed uniformly, every node and the layers' too. Pekeris's closed form gives the
traces' derivatives (five-point differences in the speeds, in f64; $-d$ for density exactly,
since $d \propto 1/\rho$ at fixed speeds) and the L2 misfit's 2 × 2 Hessian,
$\chi''_{ij} = w \langle \partial_i d, \partial_j d \rangle + w \langle d - d_{\text{obs}},
\partial_{ij} d \rangle$, against Pekeris's data for a solid 2% faster and 1% denser
($w = 1/\lVert d_{\text{obs}} \rVert^2$; the residual is 40.7% of the data). The solver's own
derivatives along the same directions come from five-point differences of its traces
($h = 10^{-2}$; for density the scheme scales exactly as the solid does), and the solver's
Hessian entries from those, with Pekeris's data and with its own for the faster, denser solid.

| | 10 m | 5 m | 5 m, `surface_slope` |
|---|---|---|---|
| Traces against Pekeris's | 15.5–28.2% | 6.4–9.5% | 4.3–8.2% |
| $\partial d / \partial(\text{speeds})$ against Pekeris's | 17.7–34.7% | 6.8–11.5% | 5.4–10.6% |
| Born against the solver's derivative | $0.8$–$1.6 \times 10^{-3}$ | $1.1$–$2.0 \times 10^{-3}$ | $1.1$–$2.1 \times 10^{-3}$ |
| Products against the solver's entries | $2$–$6 \times 10^{-4}$ | $3$–$6 \times 10^{-4}$ | $3$–$6 \times 10^{-4}$ |
| Solver's residual against Pekeris's data | 24.2% | 37.1% | 35.1% |
| $H$ (speeds², speeds–ρ, ρ²) against Pekeris's | +0.27, −33, +4.2% | +5.0, −3.9, +12.7% | −0.64, −11, −3.8% |
| its Gauss–Newton part | +0.17, +4.0, +7.4% | +7.8, +9.4, +9.2% | −2.9, −1.9, −0.52% |
| its second-order part | +2.1, −46, −8.1% | −70, −8.5, +26% | +53, −15, −16% |
| $H$ with the solver's own data | +0.84, +1.5, +6.3% | +8.0, +8.3, +9.1% | −2.7, −2.5, −0.86% |
| its second-order part | +15, +0.63, +2.5% | −2.7, +7.9, +8.6% | +7.8, −2.7, −2.2% |

Four things. (1) The Born run and the products are the solver's own derivatives to
$10^{-3}$ and a few $10^{-4}$; against the $10^{-5}$ of the physics test, the rest is the
layers, which a uniform change fills, and where the Born run's and the second adjoint run's
stress sources lack the CPML's memory terms (density's Born run is $1.1$–$1.5 \times
10^{-2}$ of its derivative, about the same absolute error on a derivative twenty times
smaller). An inversion keeps its unknowns outside the layers, where both are exact. (2) The
free surface's error carries into $J$ about as it is: the derivative is 1.1–1.3 times as far
from Pekeris's as the traces. (3) The Gauss–Newton part is off by about the traces' amplitude
error, squared: +7.8 to +9.4% at 5 m from the mirrored $v_z$'s kink (the Rayleigh wave's
swing 5.2–5.4% too large), within 0.5–2.9% with `surface_slope`; at 10 m it is close only
because the dispersion's loss of peak offsets the kink's larger excess. (4) The second-order
part correlates the residual with $\partial_{ij} d$, and against Pekeris's data the solver's
residual holds its own error, as large as a good part of the true residual: that part is then
8–70% off, and the whole entry up to 33% (10 m, speeds–density). With the solver's own data,
whose residual leaves its error out, the second-order part is within 0.6–15% and the entries
within about the Gauss–Newton part's error. So with real data the second-order terms are only
as good as the forward modelling, which they amplify; the Gauss–Newton part degrades
gracefully.

**Decision.** The illumination stays the default preconditioner; the diagonal is opt-in
(`hessian_probes`, default 0) and not worth its runs on this survey. The products are there
for what needs them: truncated-Newton steps, point-spread functions and resolution. Where the
forward error is a fair part of the residual (near a free surface at the default sampling),
prefer the Gauss–Newton product, or check the second-order part against its size first.

**Reproduce.** `just study gauss_newton_diagonal`; `cargo test --release --test hessian_study
-- --ignored --nocapture --test-threads 1`; `just physics
the_born_run_is_the_derivative_and_the_gradient_its_transpose`, `just physics
the_hessian_product_is_the_gradients_derivative`; `just unit hessian`; `just accuracy hessian_against_lambs_problem`; `cargo test --release --test
analytic_inversion gauss_newton_products_against_born -- --ignored --nocapture`.

## 2026-11-27 — A 2D solver

**Question.** Replicating the maintainer's SEG 2018 Hessian poster takes 2D elastic runs (the
poster's were plane strain, in a code we only read), and hundreds of Hessian–vector products
per matrix; in 3D each is a large run. Can the solver run 2D without a second code path, and
with everything the 3D one has (the adjoint, exact gradients, Born runs, Hessian products, the
inversion, the memory plan) exact on it?

**Design.** A grid with one node across $y$ (`points = [nx, 1, nz]`) is 2D: plane strain, the
fields the same at every $y$. The kernels skip the three $y$-derivatives of the velocity
update ($\partial_y \sigma_{xy}$, $\partial_y \sigma_{yy}$, $\partial_y \sigma_{yz}$) and of the
stress update and strain rates ($\partial_y v_y$, $\partial_y v_x$, $\partial_y v_z$), which are
zero for such fields, so a 2D step is *exactly* the 3D step of a field constant along $y$: a
unit test steps a 2D grid and a 3D slab two nodes across with its $y$-halo refilled from the
rows (`a_2d_grid_steps_as_a_3d_slab_constant_along_y`), with sources, a free surface and order
8, and they agree bit for bit. Everything built on the step — the adjoint (its transpose), the
gradient's correlations, the Born run, the Hessian's second adjoint run, the inversion — is
then the 3D code unchanged, and stays exact. What does change: no halo across $y$
(`Grid::halos`), no absorbing layers across it (`cpml::layer_widths`), the band a rebuild
saves has no part across it (`Grid::reach`), a source or receiver weighs the single row
whatever its $y$ (`Solver::axis_weights`), the stable time step sums $1/h^2$ over $x$ and $z$
only ($\sqrt{3/2}$ times a cube's), and the work splits into blocks of 16 rows
(`ROWS_2D`), since a 2D grid has one row per plane. The spacing across $y$ is set to 1 m, so
a source is a line source of its strength per metre (N/m, N·m/m) and a cell's volume is its
area times 1 m. P-SV ($v_x$, $v_z$, $\sigma_{xx}$, $\sigma_{yy}$, $\sigma_{zz}$,
$\sigma_{xz}$) and SH ($v_y$, $\sigma_{xy}$, $\sigma_{yz}$) decouple; SH stays zero unless a
force along $y$ drives it. All nine fields are still stored ($\sigma_{yy}$ is needed: plane
strain gives $\sigma_{yy} = \lambda(\varepsilon_{xx} + \varepsilon_{zz})$, and pressure reads
it), so a P-SV run carries three idle arrays; dropping them would need a separate field set.

**Closed forms** (`tests/common/line.rs`). In 2D the scalar Green's function is
$g_c = H(t - r/c)/(2\pi\sqrt{t^2 - r^2/c^2})$, whose tail never ends; with
$t = (r/c)\cosh u$ the singularity goes ($g\,dt = du/2\pi$), so each solution is an integral
over $u$ of the source's time function at $t - (r/c)\cosh u$ with smooth weights, by Simpson's
rule. The elastic Green's tensor has the same form in any dimension [@aki2002, §4.2]; in 2D
the second derivatives of the double time integral $I_c$ of $g_c$ are
$\frac{1}{2\pi r^2}[\gamma_i\gamma_j c t^2/Q - (\delta_{ij} - \gamma_i\gamma_j) Q/c]$,
$Q = \sqrt{c^2t^2 - r^2}$. A line force then gives
$v_i = \frac{f}{2\pi\rho}[\frac{1}{\alpha^2}\int(\gamma_i\gamma_j\cosh 2u - \delta_{ij}\sinh^2 u)\,w'\,du + \frac{1}{\beta^2}\int(\delta_{ij}\cosh^2 u - \gamma_i\gamma_j\cosh 2u)\,w'\,du]$,
and a line explosion of moment rate $m_0 w$ per metre $p = \frac{K m_0}{2\pi\rho\alpha^4}\int w'\,du$
and $v_r = \frac{m_0}{2\pi\rho\alpha^3}\int \cosh u\, w'\,du$. Checked against the 3D point
sources' closed forms summed along the line ($y = r\sinh s$), two derivations that share only
the medium: the explosion's pressure to $6 \times 10^{-15}$ of its peak (the same integral, so
this checks the constants), its velocity to $4 \times 10^{-9}$, the force's to
$1$–$4 \times 10^{-8}$.

**Results.** Each 2D test is its 3D counterpart on the same model cut along $y = 0$ (a sphere
becomes a disc; `planar` in `tests/common`):

| Check | 2D | 3D baseline |
|---|---|---|
| Line explosion, 100–250 m, velocity / pressure | 0.003–0.006% / 0.002–0.005% | 0.005–0.007% |
| Line force along $x$ and $z$, along, across and diagonal | 0.0002–0.0005% | 0.001–0.005% |
| Reciprocity, P-SV and SH, on and between nodes, orders 4 / 8 | $\le 4.5$ / $5.3 \times 10^{-7}$ | $\le 8 \times 10^{-7}$ |
| Dot-product test, rigid and CPML, with and without a free surface | $5.3 \times 10^{-9}$–$6.6 \times 10^{-8}$ | $\le 8.3 \times 10^{-8}$ |
| Gradient against extrapolated differences ($v_p$, $v_s$, $\rho$), order 8 | $1.8 \times 10^{-6}$, $3.5 \times 10^{-5}$, $3.2 \times 10^{-7}$ | $2.3 \times 10^{-6}$, $7.4 \times 10^{-5}$, $1.2 \times 10^{-5}$ |
| The same, walls and water | $2.8 \times 10^{-6}$, $2.4 \times 10^{-6}$, $5.8 \times 10^{-6}$ | $5.4 \times 10^{-6}$, $9.1 \times 10^{-6}$, $5.1 \times 10^{-6}$ |
| The same, rebuilt backwards, order 8 | as replayed | as replayed |
| Rebuilt wavefield's drift: free surface, layers all round, walls and water | $1.0 \times 10^{-6}$, $3.8 \times 10^{-7}$, $3.5 \times 10^{-7}$ | $\le 1.8 \times 10^{-6}$ |
| Born run against differences, order 8 / walls and water | $\le 6.1 \times 10^{-5}$ / $\le 8.1 \times 10^{-5}$ | $\le 8.6 \times 10^{-5}$ / $1.6 \times 10^{-4}$ |
| Gradient as the Born run's transpose | $\le 9.9 \times 10^{-8}$ | $\le 1.6 \times 10^{-7}$ |
| Hessian product against differences of the gradient | $\le 3.5 \times 10^{-5}$ | $\le 6.3 \times 10^{-5}$ |
| The inversion's gradient (its unknowns, two shots) | $1.7 \times 10^{-6}$ | $4.9 \times 10^{-6}$ |
| The inversion's products, $u \cdot Hv$ against $v \cdot Hu$: Gauss–Newton / full | $6.1 \times 10^{-9}$ / $3.0 \times 10^{-8}$ | |

The memory plan stays exact (`counts_what_a_run_allocates` and the gradient and rebuilt
gradient cases, with 2D runs added). In 2D the full Hessian product is 2–12% from the
Gauss–Newton one in these models (10% for $v_p$ in the gradient model), against 1.5–4.4% in
3D.

*A finding about the time-dispersion transform.* The line force first missed by 0.014–0.072%
(0.037% at 200 m along the force), whatever the grid's size (81 or 161 nodes across), and the
same with Taylor's coefficients. Run twice as long and compared over the same first 0.4 s, it
gives 0.0002–0.0005% (the line explosion likewise: 0.004–0.018% cut at 0.3 s, 0.002–0.006%
run to 0.6 s). The run is causal, so its first 0.4 s are the same either way; what
differs is the transform's pair [@koene2018], which pre-warps the source and un-warps the
traces over the whole record in the frequency domain: a 2D trace is still in its tail when
the record ends, and the cut spreads across the whole trace. In 3D a trace is quiet by then
and the cut costs nothing. So **in 2D, record past the window that matters, or opt out of the
transform** (`remove_time_dispersion = false`, at $C = 0.3$ and its own time error: 0.045–0.12%
here). It doesn't touch exactness: the adjoint takes the transform's transpose, so gradients and
Hessian products are still those of the traces as recorded.

*Speed, and many products at once.* On the cloud container's 4 cores, on the poster's grid
(101 × 101 nodes at 10 m, 1000 steps of 1 ms, layers all round, an explosion recorded as
pressure): a forward run takes 0.34 s on one thread (30 Mcells/s) and 0.28 s on four (36); at
201 × 201 and 5 m, 44 and 70 Mcells/s. A grid this small gives four threads too little each:
a full Hessian product ($v_p$, $v_s$ and $\rho$ free, 19,683 unknowns; a forward, a Born and
two adjoint runs, checkpoints replayed) took 4.4 s on one thread and 5.0 s on four. Eight
products four at a time, each in a rayon pool of one thread, took 8.7 s, against 39.8 s one
after another on four threads: 4.6 times the throughput, and the same products bit for bit.
At 201 × 201, 26.5 s against 73.3 s (2.8 times). The poster's matrix needs a product per node
and parameter of its column, about 290, so about 5 minutes here run side by side.
`examples/layered.toml` (3D) takes 24.6–24.9 s against the previous binary's 24.9–25.9 s.

*3D unchanged.* Built on PR 16's head (`237c6f4`) and compared with it, before moving onto
main (which adds only the Gauss–Newton products' replay and documents to it): every one of the
189 lines `just physics` printed there is printed the same with the change, and 152 output files are identical byte for byte
to the previous binary's, with AVX2 and with the plain loops (`run.json` apart from the
`kernels` line it names): `examples/explosion.toml` and `layered.toml` run,
`sphere-inversion.toml` by shots, a gradient of the explosion replayed and rebuilt against a
faster model's traces, the memory plans and a set-up summary.

**Decision.** 2D is a grid one node across $y$, not a second solver. It shares every line of
the adjoint, gradient, Born, Hessian and inversion code with 3D, so what the 3D tests prove
about them holds in 2D, and the 2D tests confirm it. The surface rebuild
(`gradient --surface`) refuses 2D grids, as it refuses any grid with no room inside along an
axis.

**Reproduce.** `just physics _in_2d`, `just physics line_`, `just physics
the_line_sources_closed_forms_sum_the_point_sources`; `just unit 2d`; `just unit
counts_what`; the speeds, `cargo test --release --test physics
hessian_products_side_by_side_in_2d -- --ignored --nocapture`.

## 2026-11-27 — The SEG 2018 poster's Hessian matrix: recomputed, tried for numerical error, and the 2018 code rerun

**Question.** The maintainer's SEG 2018 poster [@hagen2018] and EGU 2017 talk [@hagen2017]
show the Hessian of elastic FWI as a matrix along a column under the source, block by block
in $\rho$, $v_p$, $v_s$, built with Fichtner and Trampert's kernels [@fichtner2011hessian] by
differencing whole simulations in another code (read here for its setup and rerun unchanged
in a scratch copy; none of it is in this repository). Can this solver's exact
Hessian replicate it, what does it measure against closed forms, was what the poster and the
talk showed physical or numerical (the maintainer's hunch: mostly numerical noise), and what
does the Hessian add over the gradient?

**The matrix by blocks** (`hessian::hessian_block`, `Solver::strain_rate_at`). With
$A(m)u = s$, $A^T\tilde u = R^T W r$ and $\delta u_b = -A^{-1}(\partial_b A)u$,

$$H = G + B + B^T + L, \quad G = J^T W J, \quad B_{ab} = -\tilde u^T(\partial_a A)\,\delta u_b,
\quad L_{ab} = -\tilde u^T(\partial_a\partial_b A)\,u .$$

For the matrix between a set of nodes that takes one forward and one adjoint run, both kept
at the positions around the nodes for every step, and one Born run per column, read at the
receivers for $G$ and at the nodes for $B$: $2 + n$ runs against a product's Born and two
adjoint runs with replays per column, and each part at its own scale, where a product returns
their sum in single precision. Fichtner and Trampert's $H^1$ is $B$'s column, $H^2 = G + B^T$
and $H^3 = L$. The poster's 303 columns took 32 s in 2D (133² nodes, 580 steps, four cloud
cores) against 12–15 minutes by products, and 46 minutes and 1.2 GiB in 3D (133 × 37 × 133).
`the_hessian_between_nodes_is_the_products` (physics) holds the block to the products:
$6.8 \times 10^{-8}$ at order 8, $2.1 \times 10^{-7}$ with walls and water, $1.2 \times 10^{-7}$
and $5.7 \times 10^{-8}$ in 2D.

**The survey** (`studies/hessian_matrix.rs`). The poster's simple model: a homogeneous square
1 km on a side ($v_p$ 1500, $v_s$ 1000 m/s, $\rho$ 1000 kg/m³), a pressure source with a 10 Hz
Ricker wavelet 30 m under its top, pressure receivers along that depth, 10 m cells, observed
data from a smooth disc at the centre (radius 200 m, +100 in each parameter), the matrix on
the 101 cells under the source. Three versions in 2D: absorbing layers that work
(`column_2d_long`), a reflecting half-space 20 m under the box (`column_2d_floor`), and rigid
walls two cells outside the model with a 2 s record (`column_2d_box`), which is what the 2018
code's boundaries amounted to (below). And the absorbing one in 3D (`column`), for the point
scatterer's closed forms.

**Against closed forms** (`tests/common/explosion.rs`). The start's traces against an
explosion's pressure (in 2D a line of them): 0.012% at 80 m from the source to 0.25% at
480 m, next to the layers; 0.012–0.42% in 3D. Every Born gather against a point scatterer's
first Born term (an explosion's field, a point change of $\rho$, $\lambda$ or $\mu$ spread as
the grid's averaging spreads it, Stokes's solution to the receiver), 3D, nodes 130–530 m deep:
0.07–0.56% for $\delta v_p$, 0.08–1.0% for $\delta v_s$, 0.05–0.44% for $\delta\rho$ (medians
0.18, 0.29, 0.12%). $G$ from the solver's Born traces against $G$ from the closed form's:
0.015–0.024% in all nine blocks.

**Against itself and the misfit.** Six columns against whole products: 1.4–2.8 × 10⁻⁷
(absorbing), 0.6–1.9 × 10⁻⁷ (floor), 5–9 × 10⁻⁸ (box). Against extrapolated differences of
the gradient: 6 × 10⁻⁵–1.4 × 10⁻³ (floor), 1.3–2.5 × 10⁻³ (absorbing, where the differences
have few digits left). With the start's own data a product is $G$'s column to
0.7–1.6 × 10⁻⁷ (`coarse_without_residual`). And the curvature along fourteen directions on
the column from misfits alone (`…_along`): three or four digits of $v^T H v$, also where it
is negative and where $v^T G v$ is far off (the disc's profile in all three parameters,
absorbing: measured −41.24, $v^T H v$ −41.32, $v^T G v$ +50.90).

**What the exact matrix is.** With layers that work, $\lVert S\rVert / \lVert G\rVert =
0.0096$ between the nodes at least 100 m deep ($S = B + B^T + L$), and 99% of $S$ is on its
diagonal: the Hessian of the survey the poster describes is Gauss–Newton. $G$'s columns
oscillate along the column with a period of 40–50 m inside an envelope ±75 m wide; at one
node the Born gathers of $v_p$ and $\rho$ have a cosine of +0.99 ($v_p$, $v_s$ −0.77; $v_s$,
$\rho$ −0.68), the node's 3 × 3 block a condition number of 2750 (23 over the floor, 7.7 in
the box); of 273 eigenvalues of $G$ scaled to a unit diagonal, 86 are within a factor 100 of
the largest. Over the floor and in the box the residual is 90–260 times larger, the gradient
a transmission kernel of one sign, and $\lVert S\rVert/\lVert G\rVert$ 2.2 and 5.6.

**The diagonal is a cell's self-term.** A cell much smaller than a wavelength responds
statically to its own stress glut: for an isotropic glut $m$ the divergence of the static
equation gives $\theta_{\text{self}} = -m/(\lambda + 2\mu)$ pointwise, whatever the cell's
shape, in 2D and 3D and on the grid, so $\delta\lambda$ acts as
$\delta\lambda/(1 + \delta\lambda/(\lambda + 2\mu))$. In $v_p$ that is
$(B + B^T)_{aa} = -4g_a/v_p$, $L_{aa} = +g_a/v_p$, $S_{aa} = -3g_a/v_p$: the diagonal of the
second-order part is the gradient times a constant. Measured slopes of $S_{aa}$ on $g_a$:
−2.36, −2.13, −2.04, −2.01 × 10⁻³ at 20, 10, 5, 2.5 m, against $-3/v_p = -2.00 \times
10^{-3}$ (the dynamic correction is of order $(kh)^2$); $L_{aa}/g_a = 1/v_p$ exactly. It
vanishes in the compliance $1/(\rho v_p^2)$ (7% left), and against $G_{aa}$ it grows as
$1/h^2$ in 2D ($1/h^3$ in 3D): median $|S_{aa}|/G_{aa}$ for $v_p$ 0.0032, 0.011, 0.041, 0.15
on those grids. A matrix picture's diagonal therefore depends on the cell size and says
nothing about resolution. For $v_s$ and $\rho$ the glut is not isotropic and there is no
single constant.

**What the poster's figure is.** Three things, each read from the 2018 code and confirmed by
computing the same quantity here or by rerunning that code. (1) Its second adjoint run is
driven by the unchanged residual, so $J^T W J$ is absent: it computes $B + B^T + \frac12 L$
($H^3$ at half weight, by its constant $\nu = 0.5$). (2) Of its ten cells of C-PML two update (its 16-point operators stop
eight cells from the edge), so the model sits in a nearly closed box: rerun, the homogeneous
start returns 29–43% of the direct wave's peak after 0.9 s, and with thirty cells of layer
$3 \times 10^{-5}$ or less, the residual falling from 18–42% of the direct wave to
0.08–0.23% and the misfit 77,000-fold. (3) Its plot adds each of the nine blocks to its own
transpose. $B + B^T + \frac12 L$ from this solver's exact parts in the box, plotted that way,
correlates with the poster's figure (read back from its pixels) at −0.82 over the matrix and
−0.92 to −0.97 on the blocks' diagonals, against 0.003 for the absorbing survey: the same
structure with the opposite sign.

**The sign, and the 2018 code rerun** (commit `27817001`, rebuilt on gauss with a missing
brace added, the window widened to the column and the parts saved apart; single precision
throughout). Its kernels pair the adjoint *stress* with the forward strain rate; in a cell
made stiffer the strain falls but the stress rises, so its $H^2$, a difference of adjoint
stress fields, should cancel its $H^1$ on the diagonal where the exact ones add. Predicted per
unit of the $v_p$ gradient: −1.06, +1.07 and (half weight) +0.33 × 10⁻³; rerun at 200 m:
−1.01, +0.98, +0.33 × 10⁻³, sum +0.30 against the exact −2.0. Its stored $v_p$ gradient
passes a central-difference check of its own misfit (0.987–0.994 from 50 m down); its $v_s$
and $\rho$ gradients fail it in sign and size (correlations 0.90 and 0.33 over the column).
The true diagonal of its experiment, from second differences of its own misfit in every cell
(steps of 1% and 2% agree to 1–2%), is positive at every depth for all three parameters; its
adjoint Hessian's $v_p$ diagonal is −0.13 to −0.36 of that. This solver's exact Hessian in
the box, times one factor for the two codes' units (fitted on $v_p$), matches the true
diagonal at the nine depths 100–900 m within 10% for $v_p$ (median 3%), 6% for $v_s$ and 7%
for $\rho$ down to 800 m (22% and 34% at 900 m), and the same-cell $v_p$–$v_s$ entry within
2–9%; per unit of the $v_p$ gradient, with no factor, −2.26, −2.14, −1.91, −1.77 × 10⁻³
there against −2.24, −2.13, −1.86, −1.76 here at 200–800 m. Two whole columns differenced
the same way (a change of $v_p$ and of $v_s$ 500 m down against all 303 unknowns, 2425 runs,
steps of 1%) correlate with this solver's exact columns at 0.998 and 0.999, and at 0.98 and
0.97 without the changed cell (21–25% apart there, about the differences' own noise); the
2018 adjoint Hessian's columns, per unit, at −0.22 and +0.21, and at 0.87 and 0.75 without
the cell (0.77 and 0.65 of the size, carried by the two cells on either side). So the 2018
experiment's true Hessian is replicated; the matrix the poster showed is not it.

The 2018 code's matrix with one thing changed. A record of 1 s for 2 s: the misfit is 10⁵
times smaller, each part about 5000 times, and the correlation with the 2018 matrix 0.08, so
all but one part in 5000 of it was made by waves that had come back from the edges. Thirty
cells of layer for ten: 7000 times smaller, correlation 0.02, which a matrix holding
$J^T W J$ could not do; its $v_p$ diagonal per unit is 0.0003–0.002 where this solver's
exact diagonal in the absorbing survey, in the same units, is 0.09–1.2, and it is again
−0.14 to −0.36 of the exact self-term there. Every edge one cell further out: correlation
0.98, the $v_p$ diagonal 14–26% different, the $v_s$ and $\rho$ diagonals below 500 m of the
other sign. Its constant $\nu$ at 0.05 for 0.5: $H^1$ and $H^2$ exactly ten times larger and
$H^3$ unchanged, since the code changes a cell by 100 whatever $\nu$ and multiplies the
fields' differences by $1/\nu$, where the poster's equations change the model by
$\nu\,\delta m$; the $v_p$ diagonal of the sum changes sign at 400 m, so the weights of the
three parts followed an arbitrary constant.

**Trials: what is numerical** (`trials_…`, 45 versions with one thing changed; entries
compared as densities, $g\,\Delta t/h^2$, $X_{ab}\,\Delta t/h^4$ between different cells and
$S_{aa}\,\Delta t/h^2$ for a cell with itself, since a node's unit change stands for a cell
of area $h^2$ and the misfit sums samples).

| changed | gradient | $G$ | $S$, cells apart | |
|---|---|---|---|---|
| 20 m against 2.5 m (absorbing, 10 Hz) | 14% | 26% | 17% | |
| 10 m | 3.5% | 7.8% | 4.4% | |
| 5 m | 0.72% | 1.7% | 0.89% | second order, whatever the stencil |
| order 4, 12, 16 against 8 at 10 m | ≤ 2.2 × 10⁻⁴ | ≤ 6.1 × 10⁻³ | ≤ 7.6 × 10⁻³ | |
| Courant 0.4; layers twice as wide or 120 m further out; a 3 s record | ≤ 8 × 10⁻⁴ | ≤ 8 × 10⁻⁴ | ≤ 8 × 10⁻⁴ | |
| the 2018 code's numerics (order 16, Taylor, 1 ms, time error kept) | 6.3 × 10⁻⁴ | 1.9 × 10⁻³ | 3.8 × 10⁻³ | |
| a 1 s record | 32% | 6.7% | 47% | physics: late reflections cut |
| 5 Hz, 10 m against 5 m | 1.2% | 1.6% | 1.5% | |
| 20 Hz | 5.4% | 16% | 44% | cosine 0.91 |
| 32 Hz, 10 m against 2.5 m | 4800× | 110% | 62,000× | cosine 0.01 |
| 32 Hz, 5 m against 2.5 m | 3.0% | 13% | 20% | cosine 0.98 |
| box: walls 10 m outside instead of 20 | 40% | 43% | 75% | cosine 0.66 |
| box: walls 30 m, 40 m outside | 16%, 31% | 39%, 60% | 55%, 95% | cosines 0.83, 0.33 |
| box: record 1.9 s, 2.1 s | 8.9%, 2.7% | 9.7%, 8.4% | 8.0%, 2.9% | |
| box: 5 m cells, walls in place | 6.4% | 13% | 21% | cosine 0.98 |

At 32 Hz on 10 m cells the residual is 170 times the converged one (1.4 × 10⁻² of the direct
wave against 8 × 10⁻⁵): the grid carries nothing above $v/2h$, 75 Hz for P and 50 Hz for S
here, inside the wavelet's band, and the difference of two runs' numerical errors takes the
residual's place (the mechanism is the likely one, not isolated). A small inclusion in the
talk's medium ($v_p$ 2000, $v_s$ 1000, 500 m under the source in the 1 km model): at 8 Hz
the 10 m grid is within 2–5% of a 5 m one with either numerics; at 32 Hz against 2.5 m the
gradient is 20–23% off, $G$ 37%, $S$ between cells 38% (2018's numerics, cosine 0.94) to 75%
(order 8, 0.72), the 5 m grid within 5%, 10% and 6%; in the poster's medium at 32 Hz the
gradient is off by 5.5–7.5 times its size and $S$ by 30–42 times, cosine −0.02 (the 5 m
grid: 6.5%, 14%, 7.1%). Differencing whole runs in single precision (`trials_differenced`):
at the 2018 step of 100, Born traces 3% off for $\rho$, 10% for $v_p$ and 23–71% for $v_s$,
columns 5%, 18–20% and 42–108% (9–14% for all three in the box); best at a step of 5
(0.2–5%); at 0.05 round-off (15–83% for traces). In the box the diagonal's *look* survives everything (plotted the
poster's way the variants correlate at 0.96–0.99), because it is $-3g_a/v_p$ of a one-signed
gradient.

**What the Hessian adds.** Along the true anomaly, $v = m_{\text{true}} - m_{\text{start}}$
(`…_towards`): Gauss–Newton's quadratic puts the minimum at 0.81 of the way (absorbing), 0.31
(floor) and 0.40 (box); the full Hessian's at 3.76 in the absorbing survey and nowhere over
the floor and in the box, where $v^T H v < 0$ (−4.3 × 10⁷ against $v^T G v = +1.41 \times
10^8$; −9.1 × 10⁸ against +2.83 × 10⁹): the start is on the concave part of the misfit, and
the second-order part there is the quadratic model's breakdown, not a correction to the step.

**Decision.** (1) `hessian_block` is how a matrix between chosen nodes is computed; products
remain for single directions. (2) For the question behind the poster: the Hessian adds what
Gauss–Newton adds. Resolution and cross-talk are in $J^T W J$; the second-order part's
diagonal is the gradient times a constant and free, its part between cells 0.2% of $G$ when
the fit is good, and when the fit is poor it is large but describes curvature a Newton step
cannot use. Its one cheap, useful number is the sign of $v^T H v$ along the search direction
(one product): negative means the start is beyond a local method's reach. (3) Compare
Hessians on different grids as densities, and judge a matrix picture's diagonal knowing it
scales as $1/h^2$. (4) A closed box makes every entry an interference pattern that depends
on where the walls are; a Hessian study needs layers that are checked to absorb. (5) At
10 Hz and 10 m this survey's matrix is within 4–8% of converged and the error is the
model's sampling, second order whatever the stencil; a 32 Hz wavelet needs about 3 m.

**Reproduce.** `cargo test --release --test hessian_matrix -- --ignored --nocapture --exact
<name>`, with `<name>` one of `column` (3D, 46 min), `column_2d_long`, `column_2d_floor`,
`column_2d_box`, their `_products`, `_differences`, `_along` and `_towards`,
`coarse_without_residual`, and the trials `trials_spacing`, `trials_scheme`,
`trials_layers`, `trials_frequency`, `trials_floor`, `trials_box`, `trials_inclusion`,
`trials_talk`, `trials_finest`, `trials_talk_finest`, `trials_differenced` (seconds to
minutes each on four cores; the 2.5 m cases 7–12 minutes). They write raw matrices under
`out/hessian-matrix/`. The write-up with its figures, the scripts that make them and the
2018 code's numbers are kept with the maintainer's notes, outside the repository, as is the
2018 code.

## 2026-11-27 — The time step on a GPU

**Question.** gauss has a GeForce GTX 1080 (2016; 8 GiB) beside its six cores, and csim, the
maintainer's earlier code, stepped its elastic wavefields on such cards [@aaker2020]. How much
faster than the CPU does the forward step run there; can it be had without the build, the
Mac's binary or the browser's depending on CUDA; and can the CPU stay the reference, with a
tolerance to justify, or bit for bit?

**Design** (`src/cuda.rs`, `src/cuda/`; `run --gpu`).

- *Nothing at build time.* The kernels are CUDA C source held in the binary
  (`cuda/kernels.cu`), compiled when a run starts by NVRTC (`libnvrtc.so.12`) and launched
  through the driver's API (`libcuda.so.1`), both opened with the system's loader and declared
  by hand (`cuda/driver.rs`, some 25 functions). No crate is added and nothing is linked, so a
  build is the same with or without a GPU, the dependencies stay pure Rust, and the dev
  container needs no CUDA. Considered and left: `cudarc` (a dependency for those 25 calls),
  rust-cuda (a pinned compiler), and `nvcc` when building (the dev container has none, and
  Docker on gauss has no NVIDIA runtime, so nothing built there could be tested there).
  In a first check with a small kernel the context took 0.13 s, NVRTC 0.13 s and the driver
  0.07 s to load what it compiled.
- *The whole step on the card.* The nine fields, the eight material arrays, the CPML's
  memory and coefficients and the sponge's factors live there, and one step is up to seven
  launches in `Solver::step_with`'s order: velocities, forces, the velocities' mirrors,
  stresses, moments, the sponge, the stresses' mirrors. Copying fields across each step would
  cost more than stepping them. What crosses: the sources' values for every step before the
  run; what the receivers' terms read, kept on the card and fetched 64 MiB at a time; the
  largest velocity every hundred steps; and the fields when a snapshot or the run's end wants
  them.
- *Bit for bit, not a tolerance.* A GPU's single-precision additions, multiplications and
  divisions round as a CPU's do; what differs is that compilers for it fuse $ab + c$ into one
  rounding by default. With that off (NVRTC's `--fmad=false`) and each node's operations
  written in the solver's order, the results are the CPU's to the last bit, so the tests
  compare bits and no tolerance needs defending. A first check on the card, before any solver
  code: a stencil kernel's 4,000,000 values, none different from the CPU's; with fusing on,
  1,638,985 different, by up to $4.8 \times 10^{-7}$.
- *One thread a node,* doing what `VelocityUpdate::row` and `StressUpdate::row` do for it,
  the layers' memory included. Everything a kernel reads is one structure passed by value
  (464 bytes: 32 addresses and 52 four-byte members, laid out without padding; a kernel sends
  back its size and last members at the start of every run, and the run stops if they differ).
  The stencil's half-length is a constant when NVRTC compiles, so its loops unroll.
- *Sources and receivers.* Sources add through their point operators' terms in one thread,
  in the solver's order, since terms may share a node and additions don't commute in the last
  bit. Receivers' terms are read on the card and weighed on the host with the sum
  `PointOp::sample` takes (`PointOp::weigh`).
- *The same kernels on a CPU.* The source keeps to what C and CUDA C++ share, so the system's
  C compiler compiles it too (`cuda/host.c`, with `-ffp-contract=off`), and `cuda::Host` runs
  it a thread at a time. The tests step it against the solver with no GPU, in CI as anywhere:
  water over rock under a free surface with the sponge, uneven spacing and sources between
  nodes at order 8; a full space at order 4; a 2D grid at order 16; every field, layer memory
  and trace value compared as bits. The same test runs on a GPU where there is one
  (`VIBE_RATIONS_CUDA_REQUIRED=1` makes its absence a failure).

Forward runs only: gradients and inversions still step on the CPU.

**Method.** On gauss (`deploy/simulation-host/`: the card's driver 550.163.01 and CUDA 12.4
came with the system, so nothing was installed), built in the dev container and run from the
host, which is where the card is. The three runs of the 2026-11-25 entry: `examples/layered.toml`
(129 × 129 × 81 nodes, 1,666 steps, 18 snapshots), Marmousi2's central part
(`central-true.toml`, 241 × 41 × 141, 1,750 steps) and the whole section's grid for 300 steps
(681 × 201 × 141), each twice; Mcells/s are the run's own, interior nodes × steps over the
time stepping, the last progress line's. Each run's output files were compared with those of
the same binary on the CPU. The CPU was busy with other work throughout (load 11–12 on 12
threads), which a run on the card, one mostly sleeping host thread, hardly feels; the CPU's
own speeds in the first table are the idle machine's of 2026-11-25. Both were then measured
again on the idle machine (below).

**Results.** Mcells/s, the two runs of each within 1 of each other, and the whole run's wall
time:

| Run | GTX 1080 | | gauss's CPU, 12 threads | M1 Max, 10 threads |
|---|---|---|---|---|
| `layered.toml` | **465** | 5.8 s | 111 | 229 |
| the same without its snapshots | 512 | 5.4 s | | |
| Marmousi2's central part | **505** | 5.9 s | 117 | 198 |
| the whole section's grid, 300 steps | **664** | 13.3 s | 114 | 318 |

*On the idle machine* (2026-11-28, from 04:26 UTC, the final tree `74f5901`): the same binary
on the CPU's 12 threads, three runs, and on the card, two; medians, with the range where
there was one, and the whole run's wall time:

| Run | GTX 1080 | | gauss's CPU | | Ratio |
|---|---|---|---|---|---|
| `layered.toml` | 446 (445–447) | 5.8 s | 108 (108–109) | 21.0 s | 4.1 |
| the same without its snapshots | 510 (509–512) | 5.2 s | 110 | 20.8 s | 4.6 |
| Marmousi2's central part | 504 (502–505) | 5.7 s | 114 (113–114) | 21.7 s | 4.4 |
| the whole section's grid, 300 steps | 664 (663–664) | 11.8 s | 114 | 52.5 s | 5.8 |

A busy CPU costs the card's runs nothing in the stepping without snapshots and 0.2–1.5 s of
wall time outside it. With `layered.toml`'s snapshots the card stepped slower on the idle
machine than on the busy one (445–447 against 463–465) though the run was shorter; not
looked into. The CPU's results are untouched by the change: with main's binary (`a41d004`)
and this one, every output file of the three small runs is the same, `run.json` included,
and `just physics` prints the same 284 lines but for their durations.

*Bit for bit.* For all four runs every output file is byte for byte the CPU's: the traces, the
times, the gathers and `layered.toml`'s 18 snapshot pictures. `run.json` differs by the one
line that names the device.

*The card.* It works at 100% and 130–141 W, 61 to 67 °C over a whole-section run (77 °C at
most after dozens of runs in a row). The whole section's 19.3 M nodes take 1,665 MiB of its
8 GiB, so it would hold about 100 M. A run still holds the solver on the host as well (the
model is set up there, and the fields come back at the end): 1.95 GB for the whole section.
Outside the stepping a run spends about 1 s on the small grids and 4.5 s on the whole
section's (setting the model up on the host, as a CPU run does, 1.5 GB across each way, and
the outputs). Each snapshot fetches every field: `layered.toml`'s 18 cost 9% of its stepping.

*Blocks of threads* (`VIBE_RATIONS_CUDA_BLOCK`), `layered.toml` without snapshots and the
whole section's grid: the default, 32 × 4 × 4 along $x$, $y$ and $z$, was the fastest of
thirteen on both (510 and 662). Longer rows lose (64 × 4 × 4: 434 and 615; 128 × 4 × 1: 429 and
520), and so do short rows with more of them (16 × 16 × 2: 406 and 405). All thirteen gave the
same bits.

*Fused multiply-adds buy nothing* (`VIBE_RATIONS_CUDA_FMAD=on` then, `--gpu --fma` since
the entry of 2026-11-28): 498 and 649, 2% slower, and
nearly every trace value then differs from the CPU's, by up to $2.3 \times 10^{-5}$ of the
largest on `layered.toml` and $2.3 \times 10^{-6}$ after the whole section's 300 steps. The
step is limited by memory, not arithmetic, so bit-for-bit agreement costs nothing.

*Threads climbing along $z$* (tried in `606b8b0`, taken out in `93aa660`). csim's kernels have
each thread march up a column, keeping in registers the $2L$ values its $z$-derivative reads,
so that a plane costs one new value from memory instead of $2L$ [@aaker2020]. Done here for
the three $z$-derivatives of each update, with the same operations per node (and so the same
bits: every trace of 48 runs matched), it lost. The loop keeps every argument of the kernel in
registers: at order 8 the stress update needs 155 a thread and the velocity update 124,
against 36 and 40 for a node a thread (198 and 168 at order 16; from the assembler's report).
A block may hold 65,536, so the default block of 512 threads no longer launched
(`CUDA_ERROR_LAUNCH_OUT_OF_RESOURCES`), and with smaller blocks the card holds fewer threads
at once. One plane a thread ran 24–25% slower than before at the same block (363 against 487,
473 against 622). Climbing won part of it back, most at 4 to 16 planes, and the whole column
was always slower than those:

| Planes a thread | 1 | 4 | 16 | all | a node a thread |
|---|---|---|---|---|---|
| `layered.toml` without snapshots, best of six blocks | 386 | 461 | 475 | 427 | 510 |
| the whole section's grid, best of six blocks | 504 | 637 | 608 | 562 | 664 |

So the reads along $z$ do cost (18–33% came back with them gone), but less than the registers
that saving them took. csim keeps the registers down with a kernel per field, each with one
derivative along $z$, and takes the $x$- and $y$-derivatives from tiles in shared memory;
that is the layout to try if the forward step on the card ever limits anything, not a loop
inside these two kernels.

**Decision.** `run --gpu` stays, as an option: a node a thread, blocks of 32 × 4 × 4, no
fused multiply-adds, the CPU's results bit for bit and 4.1–5.8 times gauss's CPU (1.9–2.5
times the M1 Max). The CPU is still the reference and the default; the tests hold the two
together bit for bit, with or without a card. Not done: gradients and inversions, which is
where an inversion's time goes. The adjoint is the same step, so it needs no new update
kernels, but the checkpoints or the rebuilt field's band, the strain rates and the
correlations would have to live on the card too, within its 8 GiB.

**Reproduce.** On a machine with an NVIDIA card, its driver and CUDA's `libnvrtc`: `cargo
test --release --lib cuda -- --nocapture` (with `VIBE_RATIONS_CUDA_REQUIRED=1` so that a
missing card fails); `vibe-rations run examples/layered.toml --gpu --out out/gpu` and the same
without `--gpu`, then `diff -r` of the two directories. The whole section's 300 steps:
`examples/marmousi2/whole-true.toml` with `duration = 0.6`. On gauss the binary is built in
the dev container and run from the host (`deploy/simulation-host/README.md`). Without a card:
`just unit cuda` runs the kernels on the CPU against the solver.

## 2026-11-28 — Marmousi2: the true model under the seafloor in the start

**Question.** The 2026-11-26 entries left the centre's wrong-way $v_s$ update below 750 m
with two readings. Either the start's sediments under the seafloor, 18.2% fast, are the
cause, and L2 spreads their error over the slow waves' whole depth; or the soft seabed
itself, however well the start has it, is what these data and L2 can't see through (without
it, on the hard model, $v_s$ moved the right way). The control that separates them is the
start's side of the hard-seabed one: put the truth back under the seafloor and change nothing
else. Aaker et al. start their Overthrust inversion that way, from a smoothed truth whose
uppermost part below the seabed is the truth itself, to keep the surface waves' complications
out of the inversion [@aaker2020gji]. How much of the centre's wrong-way update comes from
the start's error there (G1: central $v_s$ at most 1.00 at 750–1500 m, the west within 0.01
of plain L2)? It uses the truth, so it is a diagnosis, not a recipe.

**Method** (`studies/marmousi2_study.rs`: `with_true_top`, `true_top`). The smooth start's
$v_p$ and $v_s$ with the truth's put back column by column, from the seafloor's first solid
node: the truth down a thickness, then a raised cosine from the truth to the start, so that
no step is left where they meet, and the start below. The water and the density are the
start's (the density is the truth's in every start here). Two tops:

- *the true top* (`true_top_l2`, `west_true_top_l2`): the truth at 475–700 m, the ten depths
  `seafloor_speeds` averages over; halfway at 725 m; the smooth start from 750 m. So every
  depth band from 750 m down starts exactly as `l2`'s does, and its error ratio and cosine
  against the smooth start compare with `l2`'s directly;
- *a thin top* (`thin_true_top_l2`, `west_thin_true_top_l2`): the truth at 475–575 m, halfway
  at 600 m, the smooth start from 625 m. How much of the top has to be right?

Five L2 iterations as `l2`, with everything below 500 m free, the top included. Each is
reported against the smooth start, so beside `l2` and `west_l2` (2026-11-23 and 26), and the
slow-wave phase check was run from each start (`true_top_phase_check`). On gauss, one study
at a time (6,282, 5,385, 4,573 and 4,688 s, the first two beside other jobs on the machine;
the check 919 s for its four starts).

**Results.** The starts:

| part | start | $v_s$ over the 250 m under the seafloor, harmonic mean, true / start | the start's L2 misfit | error at 500–750 m against the smooth start's, $v_p$ / $v_s$ |
|---|---|---|---|---|
| central | smooth | 414 / 490 m/s (+18.2%) | 0.660 | 1 / 1 |
| | thin top | 414 / 441 m/s (+6.4%) | 0.341 | 0.746 / 0.742 |
| | true top | 414 / 414 m/s | 0.224 | 0.165 / 0.164 |
| west | smooth | 431 / 448 m/s (+4.0%) | 0.234 | 1 / 1 |
| | thin top | 431 / 437 m/s (+1.6%) | 0.105 | 0.678 / 0.716 |
| | true top | 431 / 431 m/s | 0.076 | 0.130 / 0.149 |

After five iterations, error ratio and cosine with the true update, both against the smooth
start (at 500–750 m they include the truth put back; from 750 m down they are the
inversion's alone), and the misfit left, of its own start's and of the smooth start's:

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| central, true top | 31.3%, 10.6% | $v_p$ | 0.235, +0.97 | 0.959, +0.28 | 1.002, +0.08 | 0.999, +0.05 | 1.004, −0.20 |
| | | $v_s$ | 0.226, +0.97 | 1.056, +0.10 | 1.076, −0.03 | 0.991, +0.19 | 0.998, +0.22 |
| central, thin top | 36.1%, 18.6% | $v_p$ | 0.709, +0.71 | 0.993, +0.15 | 1.014, −0.02 | 1.000, −0.00 | 1.004, −0.24 |
| | | $v_s$ | 0.635, +0.78 | 1.228, −0.34 | 1.089, −0.10 | 0.994, +0.14 | 0.999, +0.16 |
| central, smooth (`l2`) | 57.9% | $v_p$ | 0.900, +0.44 | 0.994, +0.12 | 1.020, −0.15 | 1.001, −0.02 | 1.003, −0.24 |
| | | $v_s$ | 0.973, +0.25 | 1.095, −0.15 | 1.070, −0.17 | 0.999, +0.04 | 0.999, +0.15 |
| west, true top | 21.9%, 7.1% | $v_p$ | 0.284, +0.96 | 1.156, +0.14 | 1.030, +0.21 | 0.998, +0.07 | 1.007, −0.32 |
| | | $v_s$ | 0.289, +0.96 | 1.017, +0.43 | 0.938, +0.36 | 0.999, +0.07 | 0.997, +0.30 |
| west, thin top | 21.5%, 9.7% | $v_p$ | 0.740, +0.67 | 1.025, +0.22 | 0.994, +0.19 | 0.999, +0.06 | 1.005, −0.33 |
| | | $v_s$ | 0.551, +0.84 | 1.042, +0.32 | 0.932, +0.36 | 1.000, +0.03 | 0.998, +0.29 |
| west, smooth (`west_l2`) | 17.3% | $v_p$ | 1.227, +0.05 | 0.988, +0.26 | 0.986, +0.19 | 0.999, +0.06 | 1.004, −0.33 |
| | | $v_s$ | 0.714, +0.70 | 1.018, +0.31 | 0.935, +0.36 | 1.000, +0.05 | 0.998, +0.28 |

- *The truth under the seafloor is two thirds of the start's misfit* on both parts (0.660 to
  0.224, 0.234 to 0.076), and five iterations from it leave a tenth of the smooth start's
  misfit in the centre, where `l2` leaves 57.9%.
- *In the centre it takes the wrong direction out of $v_s$'s update below 750 m, but not
  the growth of the error.* The cosines are +0.10 and −0.03 at 750–1000 and 1000–1500 m,
  against `l2`'s −0.15 and −0.17, and the error ratios 1.056 and 1.076 against 1.095 and
  1.070. From $r^2 = 1 - 2s\cos\theta + s^2$ the update there is 0.45 and 0.37 times as long
  as the true one, where `l2`'s is 0.32 and 0.25: longer, and at a right angle to the true
  update instead of pointing away from it. On the hard model the cosines were +0.26 and
  +0.22. $v_p$ gains at both depths (0.959 and 1.002 against 0.994 and 1.020). So G1 isn't
  met even with the truth in the top.
- *Left free, the true top is spoilt.* At 500–750 m the error grows from 0.165 to 0.235 of
  the smooth start's for $v_p$ and from 0.164 to 0.226 for $v_s$ in the centre, and in the
  west from 0.130 and 0.149 to 0.284 and 0.289. What the data still miss below is partly put
  into the top, where the slow waves are most sensitive: the trade between the top and what
  lies under it runs both ways. (The thin tops, whose error at 600–725 m is still the smooth
  start's, improve there instead, except the west's $v_p$: 0.678 to 0.740.)
- *A top that is half right is worse than the smooth start at 750–1000 m*: from the thin
  top, still 6.4% fast over the 250 m, $v_s$ there ends at 1.228 with a cosine of −0.34,
  against `l2`'s 1.095 and −0.15 (1.089 and −0.10 at 1000–1500 m). The start smoothed through
  its slownesses, 11.4% fast, gave 1.147 and −0.41 against its own start (2026-11-26). So as
  the start's error under the seafloor shrinks, the wrong-way update at 750–1000 m grows,
  until the error is gone.
- *In the west*, whose smooth start was within 4%, $v_s$ below 750 m ends where `west_l2`
  leaves it (1.017 and 0.938 against 1.018 and 0.935) and $v_p$ worse at 750–1500 m (1.156
  and 1.030 against 0.988 and 0.986), much as after layer stripping (1.133 and 1.022). From
  the thin top it ends in between ($v_s$ 1.042 and 0.932, $v_p$ 1.025 and 0.994). So where
  the smooth start already predicted the slow waves, the truth in the top gains nothing
  below it and costs $v_p$ a little.
- *The slow-wave phase check still cuts the centre with the truth in the top.* From these
  starts the line is at 485 m/s on both parts (the truth's slowest seabed, 345 m/s; the
  smooth starts put it at 616 and 690 m/s), so the windows end at 1250 m, and the truth's
  delays put no limit inside a window up to 1.2 Hz. The data's phase at 1.2 Hz still cuts 5
  of 10 sides in the centre from the true top, at 275–725 m, and 6 from the thin top (four at
  275–695 m, two within 75 m of the windows' end), where the smooth start had 6 cut, with its
  own line and windows to 1.6 km; in the west 2 and 1, against 2. The lines and windows
  differ, so the counts compare only roughly, but they say what the inversions do: with the
  top exactly right, the centre's traces after the slow waves' line are still more than half
  a cycle from the data on half the sides, so what the check finds there is not the top's
  error alone.

**Decision.** The start's error under the seafloor is not what keeps the centre's $v_s$
from improving below 750 m. With the truth there the update no longer points away, but it
doesn't point at the truth either, and the error still grows; the hard-seabed control, which
moved the right way, differs in the truth, not in how well the start has it. So a better
shallow start from the data (the slow waves' dispersion inverted for $v_s$ under the
seafloor, where the last two entries pointed) can't be the remedy by itself: at best it does
what this control does, fits two thirds of the misfit and helps $v_p$, and done by halves it
makes 750–1000 m worse. The whole section stays unrun. Next, the one run this control leaves
open: the true top held fixed (`fixed_above = 750` from the same start), which says whether
the deeper update turns towards the truth once it can't trade with the top. If it does, the
order of work is a shallow model from the data and then holding it; if it doesn't, the
remedy has to act on the misfit below the top (the soft-seabed staging of the literature,
$v_p$ before $v_s$ and $v_z$ before $v_x$) and not on the start.

**Reproduce:** `just in marmousi2-study true_top_l2` (and `west_true_top_l2`,
`thin_true_top_l2`, `west_thin_true_top_l2`; about 77 minutes each on gauss),
`true_top_phase_check` (15 minutes), after `just marmousi2`;
`cargo test --release --test marmousi2_study the_true_top` for the blend.

## 2026-11-28 — Fused multiply-adds as an option

**Question.** A fused multiply-add rounds $ab + c$ once instead of twice, and a CPU or a GPU
does it in one instruction. The update loops have never used it, since a fused product rounds
differently and the plain, the AVX2 and the GPU's steps are held together bit for bit. How
much faster is the step with it, on the CPU and on the card, and how far do the results move?

**Design** (`run --fma`; `VIBE_RATIONS_SIMD=fma` for every command; `src/simd.rs`).

- *A third copy of the loops.* The rows are generic over `simd::Arithmetic`, whose
  `product_plus(a, b, c)` is `a * b + c` for `Separate` and `a.mul_add(b, c)` for `Fused`.
  The plain and the AVX2 copies take `Separate` and compile to what they were. The fused copy
  (`Kernels::Fma`) is compiled with AVX2 and FMA on x86-64 and picked only when asked for and
  the CPU has both. On 64-bit ARM it is the plain build, where the instruction always exists.
  WebAssembly has none.
- *What is fused:* each term of a derivative into the sum so far (`Stencil::accumulate`),
  the CPML's memory and its damped derivative (`cpml::update`), the material's factor times
  the sum of derivatives into the field (`add_sum`), and the first product of a normal
  stress's row. Writing `add_sum` as a product plus a sum took `(sign * b) * s` for
  `sign * (b * s)`, which is the same bits for a sign of $\pm 1$.
- *On the card* `--fma` with `--gpu` hands the choice to the compiler (NVRTC's `--fmad=true`,
  OpenCL's `FP_CONTRACT ON`), which fuses what it likes. The environment variable
  `VIBE_RATIONS_CUDA_FMAD` of the entries of 2026-11-27 and "Inversions on a GPU" is gone:
  `gradient --gpu` and `invert --gpu`, which have no `--fma`, fuse on the card under
  `VIBE_RATIONS_SIMD=fma`, and so does `run --gpu`.
- *Off by default*, and the default never picks it.

**Results** (gauss, idle, tree `52f2a72`; CPU on 12 threads, three runs each and the median
with every run within 1% of it; the card two runs each; default and fused alternating).

| Run | CPU default | CPU fused | | GTX 1080 default | GTX 1080 fused | |
|---|---|---|---|---|---|---|
| `layered.toml` | 109 | 111 | +1.8% | 446 | 439 | −1.6% |
| the same without its snapshots | 110 | 113 | +2.7% | 511 | 501 | −2.0% |
| Marmousi2's central part | 114 | 117 | +2.6% | 503 | 494 | −1.8% |
| the whole section's grid, 300 steps | 116 | 118 | +1.7% | 662 | 651 | −1.7% |

Mcells/s. By wall time the CPU's runs are 1.7–2.9% shorter. A gradient of the central part
with checkpoints took 101.8 s fused against 103.5 s (−1.7%), one run each.

How far the traces move, as the largest difference over the default's largest value, worst
file of each run:

| Run | CPU fused from CPU default | GPU fused from GPU default | CPU fused from GPU fused |
|---|---|---|---|
| `layered.toml` (1,666 steps) | $2.1 \times 10^{-5}$ | $2.3 \times 10^{-5}$ | $2.3 \times 10^{-5}$ |
| Marmousi2's central part | $5.1 \times 10^{-6}$ | $5.8 \times 10^{-6}$ | $6.0 \times 10^{-6}$ |
| the whole section's grid, 300 steps | $2.9 \times 10^{-6}$ | $2.3 \times 10^{-6}$ | $2.1 \times 10^{-6}$ |

Nearly every value differs in its last bits. The fused gradient is within
$4.5 \times 10^{-7}$ ($v_p$), $4.6 \times 10^{-7}$ ($\rho$) and $2.6 \times 10^{-6}$ ($v_s$)
of the default's. A fused run repeats bit for bit, on the CPU and on the card, but the two
fuse different products and so differ from each other as much as each does from the default.
With the option off nothing moved: `just physics` prints the same 284 lines as main
(`0dd7470`), and the default loops' output files are main's byte for byte (`layered.toml`
27 files, without snapshots 9, the central part 7, `run.json` included).

A first look in a cloud container (4 shared cores, noisy) had shown 6% on `layered.toml`
(104 against 98 Mcells/s). On the idle machine it is 2–3%.

**Decision.** The option stays and stays off. On gauss's CPU it buys 2–3%, on the card it
costs 2%, and either way the step is limited by memory more than by arithmetic. Against that,
the default's results are the same bits from the plain loops, the AVX2 loops, CUDA and OpenCL,
which is what lets the tests compare bits instead of defending a tolerance. On the M1 Max, where
the fused copy is the only other one, it buys 6–7% (221 and 217 to 235 and 232 Mcells/s on
`layered.toml`, 2026-11-30), with the traces $2 \times 10^{-5}$ of the peak from the
default's.

**Reproduce.** `vibe-rations run examples/layered.toml --out out/default` and the same with
`--fma --out out/fused` (and both with `--gpu`), then compare the `.npy` traces.
`cargo test --release --lib the_fused -- --nocapture` prints how many values of a small run
differ and by how much (176,217, by up to $6.9 \times 10^{-7}$ of an array's peak), and
`cargo test --release --lib cuda -- --nocapture` the same for a card.

## 2026-11-28 — Inversions on a GPU

**Question.** The 2026-11-27 entry stepped forward runs on gauss's GTX 1080 at 4.1–5.8 times
its CPU, bit for bit, and left gradients and inversions on the CPU, which is where an
inversion's time goes. Can the checkpointed gradient run on the card with the CPU's results
bit for bit, and how much faster is a whole inversion then?

**Design** (`src/cuda/replay.rs`, `inversion::Compute`; `gradient --gpu`, `invert --gpu`).

- *The replay, on the card.* `gradient::gradient`'s checkpointed replay, step for step:
  forward with a checkpoint at the start of every segment; the misfit and its derivative on
  the host; then the adjoint run back while each segment is replayed from its checkpoint, the
  segment's forward velocities kept, and the strain rates and correlations taken every step.
  Everything stays on the card but the checkpoints, which go down to the host on the way
  forward and come back up one a segment, since the card has 8 GiB and the host 62. The
  traces cross once for the misfit, the residuals once as the adjoint's sources and the sums
  once at the end. Rebuilding the field backwards isn't offered: an inversion on the card
  replays checkpoints whatever `reconstruct` says, and says so.
- *Three kernels more:* `strain` (the forward strain rate at $n + \frac12$, or the adjoint
  strain rate added into the adjoint strain), `correlate` (the sums in double precision, as
  `gradient::correlate` takes them, the free surface's terms included, and the illumination)
  and `copy` (a step's velocities into the segment's slots). The adjoint's residuals enter
  through `inject` as `Adjoint` injects them, zeros skipped as it skips them, so the same
  additions are made; the pressure residuals go into the adjoint strain through the same
  kernel.
- *An inversion's runs.* `Compute::Device` holds a function that opens the card, and every
  run (each shot's gradient, each trial's forward run) opens it afresh, since memory goes
  only with the context (no `cuMemFree` here); NVRTC's PTX is kept for the process, so the
  kernels compile once.
- *Tested without a card.* `cuda::Host` runs the same kernels on the CPU, so the tests compare
  every value as bits with the solver's anywhere: a gradient with a free surface, water and
  pressure receivers at order 8, a full space at order 4 and a 2D grid at order 16
  (`a_gradient_on_the_kernels_is_the_solvers_bit_for_bit`), and a two-iteration inversion
  (`an_inversion_on_the_kernels_is_the_cpus_bit_for_bit`); on a card,
  `a_gpu_makes_the_solvers_gradient_bit_for_bit`.

**Method.** Marmousi2's central 6 km (`examples/marmousi2/central.toml`: 241 × 41 × 141 nodes
at 25 m, 1,750 steps, 5 shots, 201 seafloor receivers of $v_x$ and $v_z$, $v_p$ and $v_s$
inverted below 500 m, plain L2) with 30 iterations and `reconstruct = false`, against
observed data from `run --shots` of `central-true.toml`, run three times on gauss one after
another: on the CPU's 12 threads (main's binary, `f2843ad`), on the card, and on the card
with fused multiply-adds (`VIBE_RATIONS_CUDA_FMAD=on`), the last two with this work's binary
(`14e571c`). Each log line is timestamped and each iteration's model kept
(`docs/analysis/run_timed.sh`); `docs/analysis/compare_inversions.py` compares the runs.
Nothing else ran on gauss during the card's runs (load 0.1–0.3 at their ends). During the
CPU run's iterations 3–5 this binary was built and tried beside it (17:16–17:36 UTC), so
those three are left out of its timing; they took 647–661 s against 641–645.

**Results.**

*Bit for bit.* On the card all seven `cuda::` tests pass, and the inversion is the CPU's to
the last bit: the 31 misfits, and at every iteration each of the grid's 1,393,221 values of
$v_p$ and of $v_s$.

*Time:*

| | gauss's CPU | GTX 1080 | Ratio | GTX 1080, fused |
|---|---|---|---|---|
| The start: misfit and gradient, 5 shots | 529 s | 157 s | 3.38 | 158 s |
| An iteration, median (range) | 642 s (641–645) | 183 s (180–183) | 3.51 | 184 s (183–185) |
| 30 iterations, end to end | 5 h 30 min 40 s | 1 h 33 min 51 s | 3.52 | 1 h 34 min 40 s |
| The host's CPU time (share) | 196,342 s (989%) | 1,023 s (18%) | | 1,024 s |
| Largest resident size | 4.45 GiB | 2.86 GiB | | 2.87 GiB |

Every step was taken at its first trial, so an iteration is the trial's five forward runs
and then five gradients at the accepted model: 113 s of the CPU's iteration (22.6 s a run, as
the 2026-11-27 entry's 21.7 s) and 26 s of the card's (5.2 s, against its 5.7 s), so the
forward runs alone gain 4.3, as before. A shot's gradient takes 106 s on the CPU and 31.3 s on
the card, 3.4 times: 4.7 forward runs' time on the CPU, 6.0 on the card. Where the card's
extra goes wasn't measured. Its likely parts are the checkpoints' trips (a whole state each,
24 a run), the correlations in double precision, which the GTX 1080 does at 1/32 of its
single-precision rate, and a segment's velocities copied every step. `nvidia-smi` every 30 s
read 100% use at the median, but at 307 MiB, the forward passes before the adjoint's arrays
are allocated (2,483 MiB after), mostly 53–78%: those passes copy each checkpoint down
synchronously, which probably stalls the card.

*Fused multiply-adds* are 1% slower, as in the forward step, and no longer the CPU's: the
start's misfit differs in the eighth digit (0.66044938279 against 0.66044937626) and the
models from iteration 1 (931 of $v_p$'s values, by up to $1.2 \times 10^{-7}$ of a value).
L-BFGS carries the difference on and it grows: $v_p$'s largest is $2.4 \times 10^{-6}$ by
iteration 4, $4.1 \times 10^{-4}$ by 20 and $2.9 \times 10^{-3}$ at 30 (rms $3.0 \times 10^{-6}$; 191,428
values differ), with the final misfit 0.1217004 against 0.1216969. The errors against the
truth agree to four digits.

*What the inversion did,* the same in all three: the misfit fell to 18.4% of the start, but
the model moved away from the truth. $|m - m_{\text{true}}| / |m_0 - m_{\text{true}}|$
within four nodes of the receivers' plane is 1.046 for $v_p$ and 1.039 for $v_s$ over
500–3100 m; 1.32 and 1.51 at 500–1150 m, 1.06 and 1.13 at 1175–1800 m, and only $v_s$ below
1825 m is better than the start (0.992). That is this part's behaviour under plain L2
without the slow waves' mute (the 2026-11-21 and 23 entries), here over 30 iterations
instead of 5.

*Gullfaks,* a larger grid: the maintainer's 2D elastic model of the field extruded at 20 m
(501 × 51 × 150 nodes, 10 km × 3 km with water to 200 m), five explosions 40 m deep with a
2 Hz Ricker wavelet, 451 seafloor receivers of $v_x$ and $v_z$, 1,740 steps of 2.3 ms; the
start smoothed over 250 m as Marmousi2's is; $v_p$ and $v_s$ inverted below 220 m (2,192,106
unknowns), 30 iterations, checkpoints. Its observed data took 67 s for the five shots on the
card against 5 min 19 s on the CPU (4.8 times), every trace and picture the same. The three
inversions, one after another, each alone on the machine:

| | gauss's CPU | GTX 1080 | Ratio | GTX 1080, fused |
|---|---|---|---|---|
| The start: misfit and gradient, 5 shots | 1,486 s | 386 s | 3.85 | 388 s |
| An iteration, median (range), one trial | 1,807 s (1,799–1,811) | 449 s (447–449) | 4.03 | 452 s (445–452) |
| Iteration 24, two trials (step 0.44) | 2,134 s | 513 s | 4.16 | 516 s |
| 30 iterations, end to end | 15 h 33 min 45 s | 3 h 51 min 47 s | 4.03 | 3 h 53 min 8 s |
| The host's CPU time (share) | 499,582 s (891%) | 2,050 s (14%) | | 2,049 s (14%) |
| Largest resident size | 11.36 GiB | 6.98 GiB | | 6.98 GiB |
| On the card | | 5,997 MiB | | 5,997 MiB |

The card's inversion is the CPU's to the last bit here too: all 31 misfits, and at every
iteration each of the grid's 3,832,650 values of $v_p$ and of $v_s$, through iteration 24's
shortened step. On this larger grid the card gains more: a shot's gradient 297 s against
77 s (3.85 times, against Marmousi2's 3.38), a trial's forward run 64 s against 12.6 s (5.1),
and the card was at 100% use at the median in the forward passes (575 MiB) as well as in
the gradients' adjoint passes (5,997 MiB). The trial is 18% of the CPU's iteration and 14% of
the card's, as on Marmousi2. With fused multiply-adds the start's misfit differs in the
eighth digit (0.26860851957 against 0.26860855677) and the models diverge faster than on
Marmousi2: $v_p$'s largest difference $9.5 \times 10^{-5}$ of a value at iteration 2,
$2.1 \times 10^{-3}$ at 10 and $5.5 \times 10^{-3}$ at 30 ($v_s$ $7.3 \times 10^{-3}$; rms
$6 \times 10^{-6}$ and $7 \times 10^{-6}$), the final misfits 0.0042638 against 0.0042640,
the errors against the truth the same to four digits.

The inversion brought the misfit down to 1.59% of the start, every step at its first trial
but iteration 24's, yet the model is no closer to the truth overall: within four nodes of
the receivers' plane $|m - m_{\text{true}}| / |m_0 - m_{\text{true}}|$ is 1.012 for $v_p$ and
1.044 for $v_s$ over 220–2660 m. By depth, $v_p$ is worse at 220–820 m (1.28) and better at
840–1440 m (0.81), and $v_s$ better at 220–1440 m (0.78, 0.92) and worse at 1460–2060 m
(1.17). Not looked into: it isn't this entry's question.

**Decision.** `gradient --gpu` and `invert --gpu` stay as options, with the CPU the reference
and the default and the tests holding the two together bit for bit with or without a card.
On gauss an inversion is 3.5 times faster on the card on Marmousi2's central part and 4.0
times on Gullfaks's grid, with 2.75 times as many nodes, at the CPU's results to the last
bit, so inversions there go to the card. Gullfaks's 3.8 M nodes take 5,997 MiB of the card's
8,192 at the default checkpoint interval, so at that record length about 5 M fit without a
shorter one. Fused multiply-adds stay off. Two leads, neither tried: when the line search's
first trial is a gradient run rather than a forward run, an accepted trial (all here but
Gullfaks's iteration 24) needs no second forward pass, which would save 14% of an iteration
on the card and 18% on the CPU, on both grids, at the same bits; and copying the checkpoints
asynchronously, into pinned memory, may lift the card's forward passes on small grids from
53–78% use.

**Reproduce.** On gauss, from a worktree with Marmousi2's model files (`just marmousi2`):
`vibe-rations run examples/marmousi2/central-true.toml --shots --out out/marmousi2/observed`;
`central.toml` with `iterations = 30` and `reconstruct = false`; then
`docs/analysis/run_timed.sh out/cpugpu/cpu vibe-rations invert <config> --out
out/cpugpu/cpu/out`, the same with `--gpu` into `out/cpugpu/gpu`, and with
`VIBE_RATIONS_CUDA_FMAD=on` (`VIBE_RATIONS_SIMD=fma` since "Fused multiply-adds as an
option") into `out/cpugpu/gpu-fma`; and
`python3 docs/analysis/compare_inversions.py marmousi2 <config>
examples/marmousi2/25m-central out/cpugpu/cpu out/cpugpu/gpu out/cpugpu/gpu-fma` (numpy).
About 5.5 hours on the CPU and 1.6 on the card.
Gullfaks's model is the maintainer's and stays out of the repository; its runs were the same
commands on its extrusion (15.6 hours on the CPU, 3.9 on the card).

## 2026-11-29 — Marmousi2's sections run long: the bottom layer's α, and a drift at the source in 3D

**Question.** `examples/marmousi2-2d.toml` (the central 6 km at 25 m in 2D, the transform off,
$C = 0.3$) drained after its 4 s and then grew again from about 20 s. Where, why, and what
cures it without spoiling the 4 s traces? The web page lets a visitor run it that long.

**Method.** The M2 review ran it to 60 s with snapshots and varied one thing at a time:
rigid walls (`pml_width = 0`); the model made constant along z inside the bottom layer, still
varying along x; the bottom layer homogeneous; `pml_alpha_frequency = 5.0` ($\alpha_{\max} =
5\pi$ against $1.2\pi$, the source's frequency); `pml_sponge = 0`. The 4 s traces with α at
5 Hz were compared with the example's and with a reference on a grid 380 nodes wider on each
side and below (the model padded with its edges). Then `marmousi2-central.toml`, the same
section in 3D with the transform on, was run to 60 s, and to 30 s with α at 1.2 and 5 Hz.

**Results.** In 2D the largest $|v|$ fell to $5 \times 10^{-4}$ of its peak by 19 s and then
doubled every 10.9 s, always at $k$ = 132–135, $x$ = 1.0–1.4 km: inside the bottom layer.
Rigid walls stayed bounded ($6$–$8 \times 10^{-6}$); the model constant along z in the layer
still grew; the layer homogeneous, or α at 5 Hz, drained to $1.1 \times 10^{-6}$ of the peak
by 60 s. Without the sponge the left side layer blew up from about 7 s, so the side layers are
held by the sponge and the bottom one, which has none, is the one with too little α where the
model varies along it. With α at 5 Hz the 4 s traces move by $6.2 \times 10^{-3}$ of their
peak ($v_x$; $3.3 \times 10^{-3}$ for $v_z$), and their error against the wider grid is about
the same ($1.14 \times 10^{-2}$ and $1.01 \times 10^{-2}$ against $8.5 \times 10^{-3}$ and
$1.08 \times 10^{-2}$). `marmousi2_in_2d_drains_long_after_its_run`: $|v|$ at 60 s
$3.8 \times 10^{-5}$ m/s before, $5.7 \times 10^{-9}$ after (peak $4.6 \times 10^{-3}$).

In 3D the late field grows too, but otherwise: linearly, from $2 \times 10^{-5}$ m/s at 4 s
($2.5 \times 10^{-4}$ of the $7.9 \times 10^{-2}$ peak) to $2.6 \times 10^{-4}$ at 60 s, at
the source in the water (x = 3000 m, z = 25 m, a node above it), not in a layer. α at 5 Hz
made it faster ($1.5 \times 10^{-4}$ against $5.0 \times 10^{-5}$ at 30 s), and the same run
recorded for 60 s or 30 s differs long before either ends ($3.5$ against
$1.7 \times 10^{-5}$ at 9 s): the transform's pre-warped source depends on the record's
length, so it is the likely driver, perhaps of the fluid's zero-frequency modes.

**Decision.** `marmousi2-2d.toml` sets `pml_alpha_frequency = 5.0`, with a comment. The 3D
drift is recorded (AGENTS.md), not fixed: it isn't the layers, and over the example's 4 s it
is $2.5 \times 10^{-4}$ of the peak.

**Reproduce.** `just marmousi2`, then `cargo test --release --test examples
marmousi2_in_2d_drains_long_after_its_run -- --ignored --nocapture` (about 40 s). For 3D, a
copy of `marmousi2-central.toml` in `examples/` with `duration = 60.0` and no snapshots: `run`
prints the largest $|v|$ as it goes.

## 2026-11-30 — LOH.1: a layer over a half-space against its frequency–wavenumber solution

**Question.** Every check so far is against a closed form in a simple medium, or against the
solver itself. How far is the solver from an independent reference on a problem a community
agreed on, and how does that compare with what other codes have published? LOH.1 [@day2001]
is that problem for 3D elastic codes: a 1 km layer ($v_p$ 4000 m/s, $v_s$ 2000 m/s, $\rho$
2600 kg/m³) over a half-space (6000, 3464, 2700) under a free surface, a strike-slip point
source ($M_{xy} = 10^{18}$ N m) 2 km deep, and the surface's velocity at ten stations along
the direction (0.6, 0.8), the last 10 km from the epicentre, compared over 9 s.

**Method** (`examples/loh1.toml`, `examples/loh1/fetch.sh`,
`report/experiments/benchmarks/loh1.py`; the report's experiments `benchmarks/loh1`,
`benchmarks/loh1-fine` and `benchmarks/loh1-limit`). The reference is the
frequency–wavenumber solution for the last station, by a method after [@apsel1983], as SW4
distributes it [@petersson2014]: `tools/LOH.1_prose3` at SW4's tag v3.0, fetched and checked
by SHA-256, not copied (SW4 is under the GPL). It is the response to a spike of moment rate
sampled every 8 ms, convolved here with the source's moment rate, a unit-area Gaussian of
spread $\sigma = 0.06$ s delayed $6\sigma$ as SW4 runs the test (the organisers' 0.05 s as a
variant). In a configuration that is the wavelet `gaussian` with `frequency`
$= 1/(\pi\sigma\sqrt2)$ and `delay` $= 6\sigma$. The box is 12 × 14 × 5 km, layers included,
with its sides 3 km from the source and from the last station; the run is 10 s, of which the
first 9 s are compared; `pml_sponge = 0`. The horizontal velocity is turned to its radial and
transverse parts and each trace interpolated to the reference's times. Measures: the
relative L2 misfit, and the envelope and phase misfits EM and PM of [@kristekova2006]
(Morlet wavelet, $\omega_0 = 6$, 40 frequencies spaced evenly in their logarithm from 0.25
to 5 Hz), computed as ObsPy does [@beyreuther2010] but with Python's standard library (the
same percentages as ObsPy to 0.01 on trial runs).

**Results: the grids** (the default scheme; radial / transverse / vertical, in percent;
points per shortest S wavelength at 2.5 times the wavelet's `frequency`; wall times on the
cloud container's 4 cores):

| $h$ (m) | Points | Nodes | Time | L2 | EM | PM |
|---|---|---|---|---|---|---|
| 100 | 2.1 | 0.87 M | 18 s | 29.6 / 20.2 / 18.5 | 10.4 / 4.2 / 4.7 | 4.6 / 4.0 / 3.0 |
| 66.7 | 3.1 | 2.9 M | 86 s | 15.5 / 11.1 / 10.5 | 5.7 / 2.6 / 2.8 | 2.4 / 2.1 / 1.6 |
| 50 (the example) | 4.2 | 6.8 M | 260 s | 9.9 / 7.0 / 7.0 | 4.1 / 2.0 / 2.0 | 1.5 / 1.2 / 1.1 |
| 33.3 | 6.3 | 22.9 M | 1047 s | 5.8 / 3.7 / 4.0 | 3.1 / 1.6 / 1.4 | 0.9 / 0.6 / 0.7 |
| 25 | 8.3 | 54.2 M | 2689 s | 4.6 / 2.7 / 2.9 | 2.8 / 1.5 / 1.2 | 0.7 / 0.4 / 0.6 |

Every measure falls with the spacing: faster than first order from 100 to 50 m, about first
order below for L2 and PM, slower for EM. The peaks are 1.50, 1.44 and 1.31 m/s. The
times are one run's. Three runs the same day, on main's sources as they moved, gave the
same traces byte for byte. A fourth on 1 December, after set-up and misfits took `exp`, `sin`
and `cos` from the pure-Rust `libm`, moved the traces by at most $7 \times 10^{-13}$ of their
peaks and no misfit in its sixth figure. The four took 15–19, 69–86, 199–260, 891–1047 and
2689–2949 s: the cloud container's speed varies by up to 30%, so read its times loosely.

**Results: the limit is not the reference** (`benchmarks/loh1-limit`). The traces at 33.3
and 25 m differ from each other by 2.0 / 1.6 / 1.5% (L2), less than either differs from the
reference. Extrapolated to zero spacing as a second-order error, they still differ from the
reference by 4.1 / 2.6 / 2.3% and are 1.8 / 1.6 / 1.0% larger in amplitude (the projection
onto the reference); as a first-order error, by 5.8 / 4.6 / 3.7% and 1.4 / 1.5 / 1.2%. So the
solver converges to traces a few percent from the reference, about 1–2% larger. The box and
the record's end (below) are ruled out. Not tested: the reference's own accuracy and
processing (its 8 ms sampling, the convolution, its own truncation in wavenumber), and what
is left of the interface after band-limiting. The published discontinuous Galerkin misfits
(below) don't fall with the order either, which fits a floor of the reference's, but doesn't
show it.

**Results: one change at a time** (L2, EM, PM as above):

| Run | L2 | EM | PM |
|---|---|---|---|
| 100 m | 29.6 / 20.2 / 18.5 | 10.4 / 4.2 / 4.7 | 4.6 / 4.0 / 3.0 |
| 100 m, sides 15 km away (23.5 M nodes, 373–484 s, 2.07 GiB) | 29.6 / 20.2 / 18.5 | 10.4 / 4.2 / 4.7 | 4.6 / 4.0 / 3.0 |
| 100 m, record of 9 s | 29.6 / 20.2 / 18.5 | 10.4 / 4.2 / 4.7 | 4.6 / 4.0 / 3.0 |
| 100 m, `pml_sponge = 0.2` | 30.6 / 21.7 / 18.8 | 14.4 / 9.5 / 5.8 | 5.8 / 5.0 / 3.1 |
| 50 m | 9.9 / 7.0 / 7.0 | 4.1 / 2.0 / 2.0 | 1.5 / 1.2 / 1.1 |
| 50 m, `pml_sponge = 0.2` | 13.9 / 12.7 / 8.0 | 14.0 / 9.9 / 4.7 | 4.6 / 4.0 / 1.6 |
| 50 m, `surface_slope` | 9.9 / 7.0 / 5.7 | 4.1 / 2.0 / 1.7 | 1.5 / 1.2 / 0.8 |
| 50 m, `interfaces = "nodes"` | 79.1 / 56.3 / 45.9 | 9.2 / 6.7 / 7.7 | 18.8 / 13.4 / 10.9 |
| 100 m, $\sigma = 0.05$ s | 42.2 / 24.4 / 27.3 | 13.3 / 4.9 / 5.8 | 5.8 / 4.7 / 3.8 |
| 50 m, $\sigma = 0.05$ s | 13.2 / 8.8 / 9.9 | 4.8 / 2.3 / 2.4 | 1.8 / 1.5 / 1.4 |
| 100 m, $\sigma = 0.05$ s, order 4, Taylor, time error kept | 61.7 / 44.0 / 41.8 | 14.5 / 6.9 / 6.7 | 8.5 / 5.9 / 5.5 |

1. *The box.* The test's description puts the boundaries 15 km from the source (36 × 38 ×
   17 km). At 100 m that box's traces differ from the small box's by 0.09 / 0.02 / 0.06%
   (L2): the layers let the test run on 27 times fewer nodes.
2. *The record's end.* Removing the time error spreads a record's cut end over its last
   samples. A record that ends at 9 s differs from the 10 s one's first 9 s by 0.11 / 0.003 /
   0.34% (L2), and by up to 0.54 / 0.01 / 2.19% of the peak, at the very end. Hence 10 s.
3. *The plain damping reflects the trapped surface waves.* With the default
   `pml_sponge = 0.2` the traces at 100 m differ from the large box's by 7.9 / 7.9 / 3.2%
   (0.09 / 0.02 / 0.06% without it), and at 50 m the radial EM rises from 4.1 to 14.0% and
   the transverse from 2.0 to 9.9%, from about 5.5 s on. The layer traps Love and Rayleigh
   waves that run along the sides for the whole record, and the damping, which is not
   perfectly matched, sends part of them back. The model has $v_p/v_s$ of 2 and 1.73, far
   from the 3.3 that made the CPML unstable along a free surface (2026-11-20), so nothing
   here needs it.
4. *The free surface's reading.* `surface_slope` changes only the vertical trace (the
   horizontal velocities are read on their own plane): EM 2.0 → 1.7%, PM 1.1 → 0.8%, L2
   7.0 → 5.7%. The mirrored $v_z$'s kink (2026-11-23) is part of the vertical misfit and
   none of the horizontal.
5. *The interface's sampling is the largest effect.* Sampled at the nodes, the interface on
   a node acts half a node (25 m, a fortieth of the layer) away, and the surface waves carry
   that over 10 km: PM 1.5 / 1.2 / 1.1 → 18.8 / 13.4 / 10.9%, L2 to 46–79%. Band-limited
   layers (2026-11-22) are worth 11 times in phase here.
6. *The scheme.* On the 100 m grid of the original exercise, with the organisers' source,
   order 4 with Taylor coefficients and its time error has mean EM 9.4% and PM 6.6%; the
   default scheme 8.0% and 4.8%. At 1.7 points per shortest S wavelength neither is in its
   range.

**Against published numbers** (none of the codes was run here). [@kristekova2006] introduce
EM and PM with the solutions four codes submitted for LOH.3, which is LOH.1 with
attenuation: three fourth-order staggered finite-difference codes on 100 m grids (UCBL
EM 16% / PM 21%, UCSB 20 / 24, WCC1 32 / 20) and a finite-element code (CMUN 31 / 9). Ours
at 100 m with the organisers' source: 8.0 / 4.8 (means of the three components). Not like
for like: LOH.3 includes each code's handling of attenuation, and their band and processing
could not be checked. [@hermann2011] (a thesis; table 2.1) gives LOH.1 for the ADER-DG
method of [@dumbser2006] at orders 4, 5, 6: mean EM 5.0, 4.2, 5.3% and PM 1.4, 1.3, 1.4%.
Ours at 50 m with the organisers' source: 3.2 and 1.6%. [@bielak2010] take EM below 30% and
PM below 20% as a good match between codes; every grid here is well inside. [@dumbser2006]
report about 31 hours on 64 processors at order 5 (249,338 tetrahedra); the 50 m grid here
takes 200–260 s on 4 cores, twenty years of hardware later.

**Decisions.** (1) `examples/loh1.toml` is the example and the report's code comparison
(`report/sections/benchmarks.tex`), with `pml_sponge = 0`, a 10 s record and the small box,
each justified by a run above. (2) `pml_sponge = 0.2` stays the default, since it is what
keeps soft sediments along a free surface stable, but it is not harmless where a layer traps
surface waves: switch it off when $v_p/v_s$ near the surface is ordinary (the README and
the report say so). (3) Band-limited interfaces are confirmed as the default on a problem
with an independent reference. (4) `surface_slope` stays opt-in: it helps the vertical
trace only. (5) Compare a window that ends before the record does.

**Reproduce.** `examples/loh1/fetch.sh`, then `just in report-run benchmarks/loh1` (26–32
minutes on 4 cores), `just in report-run benchmarks/loh1-fine` (62 minutes, 4.6 GiB) and
`just in report-run benchmarks/loh1-limit`; the reduced results are in
`report/data/benchmarks/`. The example alone: `just in run examples/loh1.toml`.

## 2026-11-30 — The report's verification studies

**Question.** The report (`report/`) needs tables and figures which show that the solver is
numerically correct, each made by a command at a commit. Which checks does that take beyond
the physics tests' pass or fail, and what do they measure?

**Method.** `studies/verification.rs` holds one ignored test per experiment of
`report/experiments/verification/` (`just verification [name]`), each writing CSV tables,
curves and the numbers the text quotes through `tests/common/report.rs`. `tests/physics.rs`
records its identities the same way (`verification/identities`), `by_grid_spacing` of
`studies/gradient_accuracy.rs` its study (`verification/kernels`), and
`report/experiments/verification/gpu.py` compares runs on the CPU, with `--gpu=cuda` and with
`--gpu=opencl` byte for byte, and runs the library's tests which need a card. The medium is the tests' Poisson solid (3000 m/s, 1732 m/s, 2500 kg/m³) unless said; misfits are
$\lVert s - \hat s \rVert / \lVert \hat s \rVert$ over a trace; points per wavelength are
counted at $2.5 f_0$. Everything ran in the cloud container (4 threads) but the GPU
comparison, which ran on gauss (GTX 1080).

**Results.**

*Closed forms, the default scheme.* An explosion and a point force in a full space, 81³
nodes at 10 m: 0.0047–0.0074% and 0.0008–0.0055% (8.0 points per shortest P wavelength, 6.9
per S). A line explosion and line forces in 2D: 0.0018–0.0055% and 0.0002–0.0005%.

*Convergence in space.* A force across a line of two receivers (600 and 1200 m, the far
one 17.3 shortest S wavelengths away), the time error removed, Taylor stencils, the order
fitted over the three finest grids above a floor:

| Order | 2 | 4 | 8 | 12 | 16 |
|---|---|---|---|---|---|
| 2D, far | 2.003 | 3.988 | 7.85 | 10.41 | 11.97 |
| 3D, far |  | 3.981 | 7.55 | 9.43 | 11.68 |

(P waves from an explosion in 3D: 3.97 and 7.64.) Orders 12 and 16 reach the floor on grids
of 3 to 6 points per shortest wavelength, where their error sits near $3 f_0$ and the
leading term doesn't rule yet; their slopes steepen from grid to grid until the floor, so
the fitted orders are lower bounds. At 4.6 points per shortest wavelength the default's
optimised stencil misfits by 0.10% at 1200 m in 3D (0.074% in 2D) against Taylor order 8's
0.80% (0.57%), and lies below it on every grid above the floor. Two things floored the
study before it worked. **A Ricker wavelet with the default delay $1.2/f_0$ starts at
$1.9 \times 10^{-5}$ of its peak**, a step the grid can't carry: every scheme and spacing
stopped at about $1.6 \times 10^{-5}$ until the delay was $1.6/f_0$ ($5 \times 10^{-10}$).
And waves grazing the side layers left $10^{-4}$ to $6 \times 10^{-4}$ at the far receiver
with layers of 12 to 20 nodes: the 3D survey has layers 360 m thick (floor $10^{-4}$), the
2D one 480 m ($10^{-5}$).

*Convergence in time.* Order 12 at 6.9 points per shortest wavelength, the step from 0.9 to
0.1 of the limit: order 2.003 at both receivers with the time error kept (3.9% at 1200 m at
0.9 of the limit), and $6 \times 10^{-6}$ to $1.8 \times 10^{-5}$ at every step with it
removed, which is that grid's error in space.

*Dispersion.* The phase velocity of a plane S wave between two receivers 500 m apart
(exactly 1D, $h$ = 10 m, 25 Hz) against the von Neumann relation solved for $k$ at each
$\omega$: the two agree to $2.4 \times 10^{-5}$ of the speed at order 2, $1.3 \times 10^{-5}$
at order 4 and 3 to $5 \times 10^{-7}$ at order 8 (time error kept, removed, optimised),
down to 3.0–3.6 points per wavelength, where the error itself is 16%, 8.4% and 1–2%.

*Stability.* Rigid boxes of noise (32³ and 48² nodes, orders 2 to 16 and the optimised
stencil) stepped 2000 times: at 0.9 of the limit and at it the largest velocity stays within
4.2 times the start; at 1.01 and 1.05 the growth per step is 1.275–1.312 and 1.837–1.859
against $(s + \sqrt{s^2 - 1})^2$ = 1.3266 and 1.8773, a little below since a box doesn't hold
exactly the fastest-growing wave.

*Energy.* The leapfrog energy $\frac12 v^{n+\frac12} W B^{-1} v^{n-\frac12} + \frac12
\sigma^n W C^{-1} \sigma^n$ of a rigid box with two layers and a sphere changes by at most
$5.4 \times 10^{-9}$ of itself over 3 s after the source stops (orders 4 and 8, optimised):
a random walk, no trend. The 9.4 s soft-sediment run under water drains to
$3.3 \times 10^{-6}$ (order 4) and $1.3 \times 10^{-6}$ (order 8) of its peak.

*The layers by thickness*, as the largest difference from a run in a box too large to
return anything, over the direct wave's peak:

| Nodes | 5 | 8 | 10 | 12 | 16 | 20 | 24 | 30 |
|---|---|---|---|---|---|---|---|---|
| No free surface | 4.0e-3 | 7.0e-4 | 1.7e-4 | 8.7e-5 | 1.4e-5 | 6.8e-6 | 4.2e-6 | 2.4e-6 |
| A free surface | 1.0e-2 | 3.4e-3 | 1.9e-3 | 1.1e-3 | 3.6e-4 | 1.7e-4 | 8.7e-5 | 3.3e-5 |
| A free surface, `pml_sponge = 0` | 3.6e-3 | 6.3e-4 | 1.5e-4 | 7.7e-5 | 1.4e-5 | 5.9e-6 | 3.6e-6 | 2.0e-6 |

**Along a free surface the plain damping is the whole of the layers' extra reflection**: 28
times at the default 20 nodes. Without it the layers reflect what they do with no free
surface. (LOH.1, the entry above, shows the same damping on trapped surface waves.)

*A planar interface* and *Lamb's problem* repeat `just interfaces` and `just accuracy` for
the report, with the orders fitted. Reflected plane waves on three grids: midway between
nodes 0.72% (P) and 7.5% (S) at orders 1.96 and 2.02; on a node, sampled at the nodes, 35%
and 57% at orders 1.00 and 0.96; band-limited 1.2% and 12.6% at 1.84 and 1.90, a quarter of a
node off the same. Lamb's problem from 10 m to 2.5 m (10.6 to 42 points per Rayleigh
wavelength), four receivers: mirrored 15.5–28.2% down to 3.3–3.8%, at orders of only
1.12–1.47; with `surface_slope` 14.6–27.2% down to 1.3–2.2%, at 1.77–1.81. At 330 m the
mirrored Rayleigh wave is 1.24% of its travel time early at 10 m and 0.09% at 2.5 m (second
order), but its largest swing is 4.9%, 5.8%, 5.4%, 4.5% and 3.3% too large: the kink's
excess, which is what holds the mirror's order below two.

*Identities* (the physics tests, recorded): reciprocity $\le 7.8 \times 10^{-7}$ mirrored
and $1.1 \times 10^{-6}$ with the slope; the dot-product test $\le 9.6 \times 10^{-8}$ over 18
cases; gradients against extrapolated differences $\le 7.4 \times 10^{-5}$ (plain central
differences 0.3–4%); Born $\le 1.6 \times 10^{-4}$ and its transpose $\le 1.6 \times 10^{-7}$;
Hessian products $\le 6.3 \times 10^{-5}$ with Gauss–Newton 1.5–4.0% apart; the rebuilt field
$\le 1.8 \times 10^{-6}$ and its gradient $\le 6.2 \times 10^{-7}$.

*The gradient against exact kernels* (the study of 2026-11-21 by grid spacing, recorded;
20 to 8 m, 3.5 to 8.7 points per shortest S wavelength): every number of that entry's
tables reproduced. $v_s$ against the kernel at the nodes 4.15% down to 0.76% (order 1.93,
the grid's sampling of the model), against the kernel sampled alike 0.26% down to a floor of
0.01–0.02% from 12 m, where the trace's misfit stops too (0.96% down to 0.014%). $v_p$ 0.12%
at 3.5 points down to 0.008%, the same at the nodes and sampled alike since $\lambda$ sits
on the node, against a trace's 0.10% down to 0.04–0.05%. Along the Gaussian, sampled alike,
+0.19% ($v_s$) and −0.10% ($v_p$) at 3.5 points.

*A GPU against the CPU* on gauss, through CUDA and through OpenCL: three forward runs
(`examples/explosion.toml`, `examples/layered.toml`, the tutorial's 2D run), the tutorial's
gradient and its five-iteration inversion with `reconstruct = false`. Each set is 20 arrays,
3.3 MB, and both of the card's sets are the CPU's in every byte (40 comparisons). So are the
gradient's misfit and the inversion's misfit, step, trials and largest change at each
iteration. No command makes a Born run or a product of the Hessian by itself, so the
experiment also runs the library's seven tests which need a card, each alone: the step, a
gradient, and the Born run with a Hessian product through CUDA and through OpenCL, and the
Hessian between nodes through CUDA, three small models each. Seven of seven pass. A test
counts as failed there if it finds no card, skips, or runs on a device which does not keep
the CPU's arithmetic, since without a card such a test passes idly. The CPU's 20 arrays are
byte for byte those of the run at 8a6cab0, before the CPU's rows became generic over the
arithmetic (`--fma`) and before the card's step gained the Born run's hooks.

*Rerun on the pure-Rust maths library* (2026-12-01, main's 5230cf5 merged: set-up and
misfits take `exp`, `sin` and `cos` from `libm`). All fifteen experiments were rerun.
`absorbing-layers` and `dispersion` kept every byte but their provenance. Elsewhere values
moved in their last digits. The drain's residue at order 8 moved in its fourth (after
10,000 steps), and the 2D and 3D orders by at most 0.005. Lamb with the slope, the
interface, the time study and the kernels' finest grid moved in their fifth or sixth. The
identities' 2D
walls-and-water case moved most: Born's ρ $8.1 \times 10^{-5}$ to $9.8 \times 10^{-5}$,
its transpose $9.9 \times 10^{-8}$ to $1.7 \times 10^{-7}$, the Hessian's product
$3.5 \times 10^{-5}$ to $3.8 \times 10^{-5}$, and the block's Born-against-adjoint term
$7.2 \times 10^{-8}$ to $1.7 \times 10^{-7}$ of the products' (the whole block
$5.7 \times 10^{-8}$ to $1.1 \times 10^{-7}$). Its gradient check moved too, both ways
($v_p$ $2.8 \times 10^{-6}$ to $4.5 \times 10^{-6}$, $v_s$ $2.4 \times 10^{-6}$ to
$1.1 \times 10^{-7}$). These checks measure round-off in single precision (the transposes,
the block) or the extrapolation's error (ρ's plain differences stall at about $10^{-4}$), so
new last bits in the set-up move them by factors which mean nothing about the scheme. Every
test passes with room (the tolerances are $5 \times 10^{-4}$, $10^{-6}$ and
$2 \times 10^{-6}$). Since `libm` is a deliberate change which trades these baselines for
others, AGENTS.md's 2D baselines and the tests' doc comments now record the numbers before
and after it. On gauss's card the velocity traces'
hashes moved, the same through the CPU, CUDA and OpenCL, and all 40 comparisons and seven
card tests still pass.

*The kernel of $v_s$ on a plane* (2026-12-01, `fig:verification:kernels-plane`): on the
coarsest grid (20 m, 73 × 37 nodes, 2579 compared), the solver's kernel differs from the
exact one at the nodes by 5.7% of its norm, and from the exact one sampled alike by 0.27%.
Node by node the largest differences sit about 100 m beside the source and the receiver,
where the kernel changes most from one node to the next. Sampled alike, what remains is a
band along the path with the kernel's own sign: on the line between the two the solver's
kernel is 0.30–0.36% stronger, and off the first Fresnel zone the difference is small and
of either sign.

**Decision.** The studies stay ignored tests that the report's generator runs; their
reduced results are `report/data/verification/`, and `report/sections/verification.tex`
reads every number from them. A convergence study here uses a wavelet delayed by $1.6/f_0$
and thick layers. `pml_sponge` stays on by default (stability under soft sediments), with
its cost now measured for body waves as well as for LOH.1's surface waves. The mirror stays
the default free surface; the report states its order as measured, 1.1–1.5, not as second.

**Reproduce.** `just verification <test>` writes one study's tables into
`out/report/<study>/` (`just verification` all twelve, about 75 minutes on 4 cores, of which
`convergence_in_time` 32 and `convergence_in_space` 23). For the report's data: `just
report-run verification/<name>` at a clean commit, or `just report-run --stale`.
`verification/kernels` is `by_grid_spacing` of `studies/gradient_accuracy.rs` (16 minutes),
then `kernels.py`, which draws the plane of the S kernel from the raw CSV the test leaves.
`verification/gpu` needs an NVIDIA card with its driver, NVRTC and OpenCL (2.4 minutes on
gauss). Build in the container (`cargo build --release && cargo test --release --lib
--no-run`), then on the host `PATH=$PWD/target/release:$PATH python3 report/report.py run
verification/gpu --no-build`, with `VIBE_RATIONS_REPORT_TOOLCHAIN` set to the container's
`rustc --version` where the host has no `rustc`. Run as another user than the checkout's
owner, git refuses the repository and the provenance came out with no commit (`report.py run`
now stops instead, with git's message): give that one
process `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0=<checkout>`.

## 2026-11-30 — The GPU's kernels through OpenCL

**Question.** `run --gpu` needs an NVIDIA card and CUDA's compiler. Can the same step run on
other cards without a second algorithm or a second copy of the kernels, still bit for bit,
and what does it cost against CUDA on the card we have?

**Design** (`run --gpu=opencl`; `src/cuda/opencl.rs`).

- *OpenCL, of the routes there are.* It is the one interface that NVIDIA's, AMD's, Intel's
  and Apple's drivers all bring, its kernels are C, and it compiles them at run time as NVRTC
  does. So it fits what is here: source in the binary, a library opened when a run asks,
  nothing linked and no crate. Left aside, from what we know of them and without trying any:
  HIP and SYCL (a C++ toolchain when building), Metal (its own language, called from
  Objective-C), and WebGPU, which is the route for the browser and a second source in WGSL.
- *One source.* `cuda/kernels.cu` is now CUDA C and OpenCL C at once. What the two word
  differently sits behind a dozen macros, and the CUDA side of each expands to what was there:
  NVRTC's assembly for nine of the eleven kernels is unchanged byte for byte, the two
  updates among them. The other two, `inject` and `layout`, run on one thread and reword
  their test for it.
- *Two differences underneath.* An OpenCL kernel may not take addresses inside a structure,
  so there the 55 arrays are its parameters and the structure holds the numbers alone. And an
  array is a buffer the driver names, not an address, so nothing may be added to one, which
  the step never did.
- *The pragma.* NVIDIA's OpenCL compiler fuses products into sums by default: in a first
  trial with a small kernel 1,631,964 of 4,000,000 values differed from the CPU's, by up to
  $4.8 \times 10^{-7}$. With `#pragma OPENCL FP_CONTRACT OFF` at the head of the source none
  did.
- *Which route.* `--gpu=cuda` and `--gpu=opencl` ask for one. `--gpu` alone takes CUDA where
  the driver and NVRTC both are, else OpenCL, so an NVIDIA card with the driver but without
  CUDA's toolkit runs too.
- *Gradients and inversions* (`gradient --gpu=opencl`, `invert --gpu=opencl`), since "Inversions
  on a GPU" was merged while this was timed: the replay's three kernels go through the same
  macros and its code is untouched, since it never added to an address either. One thing is
  new. The correlations are summed in double precision, which OpenCL makes optional
  (`cl_khr_fp64`). Where a device has none the source is compiled without `correlate`, the
  one double in the structure becomes two ints of its size, and a gradient is refused before
  it runs: such a device steps forward runs only. The M1 Max's GPU is one (below).
- *What a driver does to the arithmetic* is asked when a device opens (`OpenCl::probe`), since
  the pragma is a request: a small kernel computes a product into a sum, a sum of three, a
  product that lands among the denormal numbers and 32 quotients, and the host compares them
  with its own. `run.json`'s device line then says "the CPU's arithmetic" or what failed, and
  the tests ask for the CPU's bits only where it passed (`OpenCl::exact`).
  `VIBE_RATIONS_OPENCL_OPTIONS` adds to the compiler's options, for trials. It found one
  thing on the GTX 1080: OpenCL lets a single-precision quotient be 2.5 units in the last
  place off, and some of NVIDIA's 32 were, though the runs' files had been the CPU's (the
  kernels divide once, at the free surface). So the source is compiled with
  `-cl-fp32-correctly-rounded-divide-sqrt` where the device offers it. With it (tree
  `b34f28b`) the card's twelve tests and the inversion's pass with both routes required,
  its device line reads "the CPU's arithmetic", `layered.toml`'s 26 files are the earlier
  ones at 467 Mcells/s, and the M1 Max writes the traces it wrote before, at 693.

**Results.** Without a card (a cloud container, PoCL's OpenCL driver for the CPU): the three
test cases leave the solver's bits, and `examples/layered.toml`'s files are the CPU's byte
for byte, at 33 Mcells/s against the loops' 104 there. The three cases' gradients and
illumination are the solver's bits there too, and two iterations of an inversion with water
give the CPU's misfits, gradient and models bit for bit.

On gauss's GTX 1080 (tree `3ce638b`, NVIDIA's OpenCL 3.0 from the driver's own packages,
nothing installed): every output file of the four runs is the same through OpenCL as through
CUDA and from the CPU, `run.json`'s device line apart (27, 9, 7 and 7 files), and the tests
pass with both routes required. Idle machine, two runs each, alternating:

| Run | CUDA | OpenCL | CUDA wall | OpenCL wall | CUDA CPU time | OpenCL CPU time |
|---|---|---|---|---|---|---|
| `layered.toml` | 446 | 475 | 5.8 s | 5.3 s | 1.7 s | 5.5 s |
| the same without its snapshots | 510 | 500 | 5.2 s | 5.0 s | 1.1 s | 5.3 s |
| Marmousi2's central part | 503 | 497 | 5.7 s | 5.5 s | 1.1 s | 5.7 s |
| the whole section's grid, 300 steps | 661 | 651 | 11.8 s | 11.6 s | 3.0 s | 11.6 s |

Mcells/s while stepping, then the whole run. The two runs of each pair agree within 0.5%.

- *The same speed.* OpenCL steps 1–2% slower where nothing is fetched and 6% faster with
  `layered.toml`'s snapshots, and its whole runs are 0.2–0.5 s shorter. NVIDIA's OpenCL
  compiles to PTX, the assembly NVRTC writes too, so the step itself should not differ much.
- *It keeps a core busy.* The OpenCL run's CPU time is its wall time: NVIDIA's driver spins
  while it waits, where the CUDA context is asked to sleep (`CU_CTX_SCHED_BLOCKING_SYNC`).
  That is probably also why fetching snapshots is faster through OpenCL, though we have not
  tested it. OpenCL has no standard setting for it.
- *Starting:* a seven-step run takes 0.78 s the first time and 0.44 s after through OpenCL,
  0.73 s and 0.63 s through CUDA.
- *Memory:* 1,665 MiB of the card for the whole section's grid either way. One OpenCL buffer
  is at most 2,026 MiB there, a quarter of the card, which is why the arrays stay seventeen
  buffers.
- *Fused* (`--gpu=opencl --fma`): 471 Mcells/s on `layered.toml` against 475, the traces
  $2.9 \times 10^{-5}$ of the peak from the default's, and not CUDA's fused bits either.

With main's gradients merged (tree `5936ffb`): `just ci` passes, the twelve `cuda` tests and
the inversion's device test pass with both routes required, the gradient's three cases and
the inversion's two iterations through OpenCL on the card among them, and `layered.toml`'s
files are still the earlier ones by either route. A gradient of Marmousi2's central part
with checkpoints, one run each on the idle machine:

| Route | Wall | CPU time | Host memory | Card memory |
|---|---|---|---|---|
| CUDA | 31.5 s | 5.8 s | 2.84 GB | 2,483 MiB |
| OpenCL | 30.3 s | 30.8 s | 2.82 GB | 2,483 MiB |
| the CPU, 12 threads (tree `52f2a72`) | 103.5 s | 1,017 s | 4.51 GB | |

The three gradients and the traces are the same files from all three. So a gradient is 3.4
times the CPU's speed by either route, and through OpenCL it again keeps one core busy for
as long as it runs. Fused (`VIBE_RATIONS_SIMD=fma` with `--gpu=opencl`) it takes 30.4 s, and
$v_s$'s gradient is $2.7 \times 10^{-6}$ of its largest value from the default's.

On an M1 Max (macOS 27.2, Apple's OpenCL 1.2, the binary cross-compiled by `just mac`, tree
`ca8bacd`; two runs each of `layered.toml` under `caffeinate -i`):

| Run | Mcells/s | Wall | CPU time |
|---|---|---|---|
| the CPU, 10 threads | 221, 217 | 10.3, 10.5 s | 75, 78 s |
| the CPU with `--fma` | 235, 232 | 9.7, 9.8 s | 76, 76 s |
| `--gpu=opencl` | 700, 682 | 4.3, 3.5 s | 1.7, 1.7 s |
| `--gpu=opencl --fma` | 703, 674 | 3.7, 3.6 s | 1.6, 1.7 s |

- *It runs, three times faster than the CPU.* Apple's driver took the source as it is. It
  doesn't keep a core busy, as NVIDIA's does.
- *Not the CPU's bits.* 22 of the 26 files differ. The traces are $2.2 \times 10^{-5}$
  ($v_x$), $2.3 \times 10^{-5}$ ($v_y$) and $1.6 \times 10^{-5}$ ($v_z$) of their peak from
  the CPU's. That is the size of fusing: the CPU's own `--fma` is 1.9–$2.1 \times 10^{-5}$
  from its default there, and the card with `--fma` 2.1–$3.7 \times 10^{-5}$.
- *No gradients.* The GPU has no double precision, so `gradient --gpu=opencl` refuses in
  0.14 s, as designed.
- *Fused on the CPU* is 6–7% faster there, against gauss's 2–3%. On the card it changes
  nothing we can measure.

Why the bits differ we have not found. What we ruled out, each with a run there:

- *Fusing and reordering.* The probe (above, written for this) finds neither: the product
  into a sum, the sum of three and the 32 quotients are the host's bits.
- *The optimiser.* With `-cl-opt-disable` the run steps at 96 Mcells/s and writes the same
  traces as the optimised one.
- *The one division* in the kernels, at the free surface. Without the free surface the
  traces differ as much ($1.4 \times 10^{-4}$ to $1.1 \times 10^{-3}$ of far smaller
  peaks).

What we did find: the GPU has no denormal numbers. With the time-dispersion transform off,
the first samples that differ are the CPU's smallest denormals, $-1.4 \times 10^{-45}$, which
the card writes as zero: sample 11 for $v_z$, 17 for $v_x$ and $v_y$, ahead of the wave. But
the differences then grow to $10^{-4}$ of the peak, and a flushed $10^{-45}$ in a stable
linear scheme should stay that small. So something else differs, in an operation the probe
doesn't make or in a place it doesn't look. The next test is to step the card beside the
solver and find the first node that differs by more than a denormal. We have not run it.

**Decision.** OpenCL stays as the second route to a card, with the same kernels and the same
bits, and `--gpu` alone still prefers CUDA where it is whole: the speed is the same and CUDA
leaves the CPU alone. The same bits hold on NVIDIA's card and on PoCL, not on the M1 Max:
there OpenCL is a fast forward run within $2 \times 10^{-5}$ of the CPU's and makes no
gradients, and the run's device line says that it is not bit for bit. Not run yet: AMD's and
Intel's cards. Their drivers should take the same source, since it keeps to OpenCL C 1.2,
but that is an expectation and not a result.

**Reproduce.** With a card: `VIBE_RATIONS_OPENCL_REQUIRED=1 cargo test --release --lib cuda
-- --nocapture`, and `vibe-rations run examples/layered.toml --gpu=opencl --out out/opencl`
against the same without `--gpu`, then `diff -r`. Without one: unpack PyPI's
`pocl-binary-distribution` wheel, write the path of its `libpocl` into a file `pocl.icd`,
and run the tests with `OCL_ICD_VENDORS` naming that file's directory (`run` then needs
`VIBE_RATIONS_OPENCL_DEVICE=portable`, since PoCL's device is a CPU). The gradient:
`vibe-rations gradient examples/marmousi2/central.toml --observed <observed traces> --out
<dir> --gpu=opencl`, the same with `--gpu=cuda` and without `--gpu`, then `cmp` the `.npy`
files. On a Mac: `just in mac`, then `caffeinate -i out/mac/vibe-rations run
examples/layered.toml --gpu=opencl --out out/mac-opencl/gpu` and the same without `--gpu`,
with `--fma`, and with `VIBE_RATIONS_OPENCL_OPTIONS=-cl-opt-disable`.

## 2026-11-30 — The Hessian on a GPU

**Question.** The forward step, gradients and inversions run on the card bit for bit. Can the
Hessian's three routes (the Born run, its products $H\,\delta m$, and its entries between
nodes, the poster study's blocks) run there too, still bit for bit, and how much faster?

**Design** (`src/cuda/hessian.rs`; `cuda::born`, `cuda::hessian_product`,
`cuda::hessian_block`).

- *The Born run is the step with sources.* `GpuSolver::step_with` takes a hook after the
  velocity update and one after the stress update, where the CPU's Born run adds its sources.
  Two kernels fill them: `scatter_velocity` adds $\delta B/B$ times the forward velocity
  change, `scatter_stress` $\delta M$ times the forward strain rate, with the free surface's
  plane-stress moduli on the surface plane, as `MaterialChange` does.
- *A product* runs the forward and Born fields together, keeping both at checkpoints on the
  host, then the adjoint and the changed adjoint backwards with three correlations summed in
  double precision. The CPU's set-up of the adjoint pair (`hessian::Adjoints`) and its
  conversion of the sums (`Product::new`) are shared, so only the time loop is new.
- *A block* first runs the gradient, keeping nine values a position a step at the nodes'
  positions (forward velocity change and strain rate, adjoint velocity and strain), gathered
  on the card and downloaded. Each column's Born run then injects its one cell's change from
  the kept forward values (`scatter_at`) and correlates at the nodes with the kept adjoint
  values (`correlate_at`), one column after another. The CPU's `Column` and
  `Block::assemble` turn the sums into the matrix, so its parts are the CPU's.

**Checks.** On the kernels' CPU stand-in (`cuda::Host`): the Born traces, both products and
the block equal the CPU's bit for bit with a free surface, water and pressure receivers, in a
full space at order 4, and on a 2D grid at order 16. Only the 2D grid's solid surface
exercises `scatter_at`'s surface branch: under water $\lambda$ and $\mu$'s columns are zero
and $v_x$'s strain vanishes, so a mutation there passed the 3D case and failed the 2D one.
The inversion's products and its probes' diagonal on the kernels are the CPU's bit for bit.
On noether's GTX 1080 the lib's 17 GPU tests pass through CUDA and through OpenCL (NVIDIA's
OpenCL 3.0), and `just ci` passed on gauss on the same tree (295 tests).

**Results** (the poster study's blocks, `the block between … in N s`):

| Case | Grid | Columns | GTX 1080, CUDA | CPU |
|---|---|---|---|---|
| `column_2d` | 133 × 133, 352 steps | 303 | 9 s (OpenCL 18 s) | 22 s (four cloud cores; noether's eight threads the same) |
| `coarse` | 83 × 37 × 83, 431 steps | 141 | 42 s | 432 s (four cloud cores), 489 s (noether) |
| `column` | 133 × 37 × 133, 431 steps | 303 | 227 s | 1751 s (gauss, 12 threads), 2280 s (four cloud cores) |

The 3D block is 7.7 times faster on the card than on gauss's whole CPU, and the process's
peak memory is about the CPU's (1.27 against 1.31 GiB). In 2D the grid is too small to fill
the card. Every output file of `column_2d` and `coarse` is the same through CUDA, OpenCL and
noether's CPU, byte for byte.

**A finding about bits across machines.** gauss's CPU first gave other bits than noether's
card in 3D: nine of ten files differed, `times.f64` too, so $\Delta t$ did. The card isn't
the cause: gauss's own GTX 1080 gives gauss's CPU bits, and the plain loops, the AVX2 loops
and eight threads all agree on each machine. glibc picks FMA versions of `exp`, `sin` and
`cos` on CPUs that have FMA (gauss's Haswell, the cloud's) and not on noether's Ivy Bridge,
which moves $\Delta t$'s last bit and everything after it. In the 3D block that is
$1.2 \times 10^{-13}$ of the Hessian's largest entry, $1.7 \times 10^{-14}$ of the
Gauss–Newton part and about $3 \times 10^{-6}$ of the scattered and local parts and the
gradient. With `GLIBC_TUNABLES=glibc.cpu.hwcaps=-FMA,-AVX2` gauss's CPU gives noether's bits
in every file (1762 s against 1751 s).

**Decision.** The Hessian goes to the card whenever there is one: `hessian_block`, products
and the inversion's probes take a `Device`, and `VIBE_RATIONS_HESSIAN_GPU` sends the poster
study there. Bits are compared on one machine, or with glibc's FMA turned off everywhere.
Work split across machines must carry $\Delta t$ and the operator from one place, or turn FMA
off in glibc on every host, or its parts won't share bits.

**Reproduce.** Build on gauss (`cargo test --release --lib --test hessian_matrix --no-run`
in the dev container), then on a host with the card:
`VIBE_RATIONS_CUDA_REQUIRED=1 VIBE_RATIONS_OPENCL_REQUIRED=1 <lib tests> cuda --test-threads 1`,
and `VIBE_RATIONS_HESSIAN_GPU=cuda <hessian_matrix> --ignored --nocapture --exact poster`
(or `coarse`, `column_2d`; `opencl` likewise); without the variable for the CPU. Results on
noether in `/srv/data/hessian-gpu`, on gauss in `/srv/data/hessian-gpu`.

## 2026-11-30 — Shots spread over workers and machines

**Question.** An inversion's shots are independent until their gradients are summed. Can the
CPU and the GPU of one machine, and the GPUs of several machines, share them with every result
unchanged bit for bit, and how much faster is it?

**Design** (`src/shots.rs`; `invert --gpu --cpu`, `invert --worker <command>`,
`vibe-rations worker [--gpu]`).

- *Workers.* A worker is this process's CPU or card (`Worker::Here`) or a process that a
  command starts (`Worker::Process`), usually `ssh <host> vibe-rations worker --gpu`. Each
  runs in a thread of its own and takes the next shot when it is free.
- *Bit for bit.* The shots' misfits, illuminations and gradients are folded in shot order,
  whichever worker finished first, so the sums are a single worker's. Spread gradients
  replay checkpoints, as a card does.
- *A worker process* talks a binary protocol over its standard input and output: the
  configuration as TOML (`Config::to_toml`, which reads back as written for every example and
  every shot of it), the model as $v_p$, $v_s$, $\rho$ when it has changed, then a job. The
  misfit stays with the inversion: the worker sends the traces, takes back the residuals and
  returns the gradient in double precision with the illumination. A failed job leaves the
  worker in step; a broken pipe ends it.
- *When a worker takes a shot.* Each worker's last time over a shot is kept per kind of run
  (`gradient`, `forward`). A worker takes the next shot only if the shots left, each planned
  to the worker that would finish it first, give it one; otherwise it waits, since a slow
  worker's shot would end the round later than the fast ones' would. A time carries over
  between kinds by the ratio on a worker that has run both, and a CPU not yet timed is taken
  as 4 times a device (`CPU_SLOWER`; gauss's CPU against its GTX 1080, below).
- *A CPU beside a card* gets a pool of the machine's threads less one for each card, which
  feeds it.
- The Hessian's products and probes stay on the inversion's own worker.

**Checks.** A library test inverts three shots on the CPU alone and spread over the CPU, the
kernels' CPU stand-in (`cuda::Host`) and a worker on a pipe, in two orders: the models are
the same bit for bit, and a job given a wrong grid fails without unsettling the next. The CLI
test runs `invert` alone and with `--worker "vibe-rations worker"`: the same files byte for
byte. `just ci` passed on gauss with the CPU's prior below (7c95fd1, 300 tests).

**Results** (`examples/marmousi2/central.toml`, 5 shots, 3 iterations, on the idle gauss;
noether over ssh on the same network):

| Run | Workers | Wall time | Start | Iterations | Peak memory (gauss) |
|---|---|---|---|---|---|
| a | gauss's GTX 1080 | 10:22.8 | 136.0 s | 161–163 s | 2.84 GiB |
| b | + gauss's CPU | 8:11.4 (1.27 times) | 106.1 s | 128 s | 9.10 GiB |
| c | gauss's and noether's GTX 1080 | 6:03.5 (1.71 times) | 79.6 s | 94.2–94.7 s | 3.38 GiB |
| d | all three | 6:34.8 (1.58 times) | 105.8 s | 100.8, 94.5, 93.3 s | 7.29 GiB |
| d3 | all three, the CPU's prior | 6:03.4 (1.72 times) | 79.6 s | 94.1, 94.6, 94.7 s | 3.02 GiB |

In b the card took four gradient shots of each round (about 26 s each) and the CPU one
(105 s), so the CPU is 4.0 times slower than the card. In c gauss's card took three and
noether's two; a shot on noether costs 0.5–0.8 s more (2–3%), mostly the traces and
gradient over ssh at about 100 MB/s. The forward runs of the line search took 5.2–5.4 s on
either card. Every model, misfit and history file of a, b, c and d is the same file, and the
misfits are 0.6604494, 0.6418386, 0.5527304 and 0.4838006.

In d the CPU took a shot at the start, before anything had been timed, and held the start up
to its 104 s against c's 80 s; in the first line search it took a forward shot (22 s against
the cards' 5 s) for the same reason, since every forward shot goes out before any has been
timed. Carrying a time over between kinds didn't help there (d2: 105.9 s and 101.2 s), as no
worker had run both. So a CPU not yet timed is now taken as 4 times a device, as b
measured: beside one card it still takes one shot of five (the card's fourth would end with
it), beside two none, which a unit test checks (`a_cpu_is_taken_as_four_times_slower_until_timed`).
Rerun so (d3, 7c95fd1), the CPU took no shot at the start or in any iteration, and d3 took
c's time: gauss's card three shots a round, noether's two. Its models and misfits are a2's
byte for byte.

**The same bits on every machine.** With glibc's own functions, c and d would mix bits:
its `exp`, `sin` and `cos` differ between gauss's Haswell and noether's Ivy Bridge (the log's
"The Hessian on a GPU"), which moves $\Delta t$'s last bit, so the two machines' shots would
belong to slightly different operators. Round 1 therefore ran under
`GLIBC_TUNABLES=glibc.cpu.hwcaps=-FMA,-AVX2`. Instead, every
transcendental function of the set-up and the misfits (the wavelets, the absorbing layers'
profiles, band-limited interfaces, the stencil's design, the time-dispersion transform, the
misfits' filters and smoothing) now comes from
the pure-Rust `libm` crate (`src/maths.rs`), whose only code chosen by CPU is for operations
that IEEE 754 rounds exactly. `examples/layered.toml`'s files are the same on gauss's CPU
(AVX2 loops) and card, noether's CPU (plain loops) and card, and the cloud. It costs nothing
measurable: `layered.toml` took 22.5 and 22.1 s in the cloud against 21.6 and 22.3 s with
glibc, the set-up 0.14–0.15 s either way, and run a again (a2, no tunable) 10:24.8 against
10:22.8. a2's models are a's byte for byte, and c2's and d2's are a2's: on these runs
`libm` and glibc's plain functions agree in every bit.

**Decision.** Inversions on gauss take noether's card beside gauss's (1.71 times); gauss's
CPU adds 27% beside one card and nothing beside two, where it is now left idle. `libm` is the
maths library everywhere, so shots, and later Hessian columns, can go to any machine without
mixing bits. Vegard's Mac (a CPU at about twice gauss's, no double precision on its GPU) is
not tried yet.

**Reproduce.** Build the CLI on gauss in the dev container and copy the binary to the same
path on noether (`/srv/data/spread/vibe-rations`); give gauss's root an ssh key that noether's
root accepts. `central.toml` is `examples/marmousi2/central.toml` with `iterations = 3`,
`reconstruct = false`, absolute model paths and the observed traces of the log's "Inversions
on a GPU" (`/srv/data/cpugpu/marmousi2-observed`). Then, from the worktree:

```sh
V=/srv/data/spread/vibe-rations
W="ssh noether $V worker --gpu=cuda"
/usr/bin/time -v $V invert central.toml --gpu=cuda --out gpu                       # a
/usr/bin/time -v $V invert central.toml --gpu=cuda --cpu --out gpu-cpu             # b
/usr/bin/time -v $V invert central.toml --gpu=cuda --worker "$W" --out gpu-noether # c
/usr/bin/time -v $V invert central.toml --gpu=cuda --cpu --worker "$W" --out all   # d
```

Round 1 ran these at 346f5a6 under `GLIBC_TUNABLES=glibc.cpu.hwcaps=-FMA,-AVX2`, round 2 (a2,
c2, d2) at 30e4144 with `libm` and no tunable, d3 at 7c95fd1. Scripts (`runs.sh`, `runs2.sh`,
`queue3.sh`), logs and results
are in gauss's `/srv/data/vibe-rations/out/wt-spread/out/spread/`.

## 2026-12-01 — What the Hessian adds: a disk seen from every side or from the top

**Question.** The first test of the main research question: does the Hessian add information
beyond the gradient, and what? Three parts: (1) does a step that uses exact Hessian products
recover a better model than the gradient-based L-BFGS for the same work; (2) is any gain in the
Gauss–Newton part or the second-order part; (3) what do the Hessian's columns say about
resolution and the coupling of $v_p$, $v_s$ and $\rho$? And how does each answer change when
the shots and receivers surround the target, or lie on the top side alone?

**Method** (`studies/hessian_disk.rs`, `just hessian-disk <case>`). A homogeneous Poisson solid
($v_p$ 3000 m/s, $v_s$ 1732 m/s, $\rho$ 2500 kg/m³) in 2D, 1.2 km square outside 20 nodes of
CPML at 10 m, no free surface. At the centre a disk 100 m in radius has $v_p$ higher and $v_s$
lower by the same fraction (2% or 20%) and $\rho$ unchanged. The inversion starts from the
background, inverts all three inside a circle 400 m in radius (held elsewhere, clear of the
sources and receivers), so any $\rho$ is cross-talk. Sources: 10 Hz Ricker line forces along
$z$ and $x$ in turn, eight a side, 50 m inside the layers; two-component receivers every 20 m on
the same lines. *Edges*: all four sides (32 shots). *Top*: the top side alone (8 shots), the top
still absorbing, so the surveys differ in aperture alone. L2 with the balancing weights, the
illumination preconditioner, $\Delta t$, layers and coefficients' band shared by start and
truth (`shared_operator`), checkpoints replayed. Methods: L-BFGS as `invert` runs it (200
iterations); truncated Gauss–Newton and truncated full Newton (`Inversion::newton_iterate`):
preconditioned conjugate gradients on exact products, at most 10 a step, to a relative residual
of 0.1, stopping on non-positive curvature [@metivier2013; @nocedal2006], 12 steps. Scores over
the disk and 100 m about it, with $r = m/m_0 - 1$ and the truth's $a$: the error ratio
$\lVert r - a\rVert/\lVert a\rVert$ for $v_p$ and $v_s$, and $\lVert r_\rho\rVert / \lVert
a_{v_p}\rVert$ as $\rho$'s cross-talk. Work in gradient runs per shot, from one shot of each
kind timed on two cloud threads: a forward run 0.25, a Gauss–Newton product 1.78, a full one
2.97. Hessian columns for Gaussian bumps ($\sigma$ = 10 m) of each parameter at the disk's
centre, its right and top edges and 250 m right of the centre, Gauss–Newton and full at the
start, Gauss–Newton at the truth; the 3 × 3 block between the bumps gives each point's coupling.
The 16 cases ran side by side (2026-11-30 night, commit 3587272): edges at 2% on the Mac, edges
at 20% on gauss, the top on noether.

**Results.** *Models at equal work* (each survey and contrast at the smallest final work of its
three methods, 204–229 gradient runs per shot; $v_p$ error, $v_s$ error, $\rho$ cross-talk):

| Survey, contrast | L-BFGS | Gauss–Newton | Newton |
|---|---|---|---|
| edges, 2% | 0.247, 0.181, 0.035 | 0.259, 0.190, 0.036 | 0.267, 0.194, 0.038 |
| edges, 20% | 0.243, 0.155, 0.048 | 0.268, 0.172, 0.041 | 0.307, 0.200, 0.111 |
| top, 2% | 0.753, 0.674, 0.150 | 0.861, 0.825, 0.114 | 0.883, 0.848, 0.107 |
| top, 20% | 0.695, 0.728, 0.476 | 0.879, 0.875, 0.385 | 0.963, 0.799, 0.360 |

L-BFGS reaches the lowest misfit and the smallest $v_p$ and $v_s$ errors in all four; nowhere
does a Hessian-based step beat it at the same work. Early on they tie: on the edges at 2%, two
Gauss–Newton steps (28 gradient runs a shot) and 20 L-BFGS iterations (28) give 0.30 and 0.21
both. From the edges every method ends near the same model (2%: 0.25–0.26 and 0.18–0.19 after
200 L-BFGS iterations or 12 Newton steps): the data's resolution, not the optimiser, sets it.
From the top, after a few steps the inner solves use all 10 products with relative residuals of
0.6–1.0, so each step gains little, while L-BFGS keeps lowering the error at a steady rate. The
truncated steps' quadratic model predicts the misfit's fall to 4–5 digits at 2% (Gauss–Newton
and Newton alike); at 20% from the edges, Newton's first two steps met negative curvature and
predicted twice the fall that came, and its $\rho$ cross-talk rose to 0.64 before falling. Full
Newton costs 1.7 times Gauss–Newton a product and is never better.

*The Hessian's columns* (Gauss–Newton at the start, at the centre; correlations from the 3 × 3
block):

| Survey | $v_p$–$v_s$ | $v_p$–$\rho$ | $v_s$–$\rho$ | diagonal $v_p : v_s : \rho$ |
|---|---|---|---|---|
| edges | −0.12 | 0.12 | 0.59 | 1 : 11.4 : 4.8 |
| top | −0.09 | 0.23 | 0.83 | 1 : 9.9 : 9.7 |

From the edges the blocks at the centre, edges and outside agree within 10% (the illumination is
even); from the top the disk's top edge has 1.6 times the centre's diagonal. Seen from the top,
$v_s$ and $\rho$ trade off strongly (0.83), as reflections of an impedance would; that is where
the top's $\rho$ cross-talk comes from. *Gauss–Newton against full*: from the edges at 2% the
full diagonal at the centre differs by +44% ($v_p$), −20% ($v_s$), −12% ($\rho$), mostly the
cell's self-term that the 10 m bump carries (the poster's finding); 250 m outside it is within
4%. At 20% from the edges the full Hessian's $v_s$ and $\rho$ diagonals at the disk are
*negative* (−0.24 and −0.07 against +0.31 and +0.13): indefinite, which is what turned Newton's
first steps. From the top the full and Gauss–Newton blocks differ by under 15% at 2% and 27% for
$v_p$ at 20%: reflections carry a smaller second-order part than transmission through the disk.

**Decision.** In this setting the Hessian, used as truncated Newton steps, adds no model
quality for its cost: L-BFGS, which builds its curvature from gradients, matches or beats it,
and the second-order part only hurts where it makes the Hessian indefinite. What the Hessian
does add is the resolution and coupling L-BFGS never states: here that $v_s$ and $\rho$ are
coupled at 0.59 from every side and 0.83 from the top, while $v_p$ stands nearly apart. Not yet
settled: a free surface on the top survey, and the 3D sphere. Smaller, adaptive inner budgets
(below) leave the verdict as it is.

**Smaller inner budgets** (`_gn5`, `_newton5`, e749068, run on the Mac on 2026-12-01). The same
steps with at most 5 products each, to Eisenstat and Walker's second forcing term
[@eisenstat1996] (the tolerance $0.9\,(\lVert g_k\rVert/\lVert g_{k-1}\rVert)^2$ in the
preconditioner's norm, safeguarded, capped at 0.9, starting at 0.5), for 24 steps. Each against
the fixed budget and L-BFGS at its own final work ($v_p$ error, $v_s$ error, $\rho$ cross-talk;
\* past L-BFGS's last iteration, at 251–253, so its final model):

| Case | Work | Adaptive, 5 | Fixed, 10 | L-BFGS |
|---|---|---|---|---|
| edges 20%, Gauss–Newton | 178 | 0.274, 0.175, 0.043 | 0.271, 0.174, 0.042 | 0.250, 0.160, 0.043 |
| edges 20%, Newton | 256 | 0.277, 0.177, 0.042 | 0.298, 0.190, 0.097 | 0.230, 0.149, 0.053\* |
| top 2%, Gauss–Newton | 180 | 0.884, 0.854, 0.103 | 0.870, 0.837, 0.111 | 0.783, 0.717, 0.136 |
| top 2%, Newton | 279 | 0.885, 0.854, 0.103 | 0.875, 0.837, 0.111 | 0.736, 0.653, 0.159\* |
| top 20%, Gauss–Newton | 162 | 0.915, 0.869, 0.345 | 0.902, 0.896, 0.371 | 0.756, 0.775, 0.463 |
| top 20%, Newton | 270 | 0.907, 0.853, 0.355 | 0.954, 0.788, 0.371 | 0.677, 0.714, 0.473\* |

Gauss–Newton ends within 0.03 of the fixed budget; L-BFGS still leads in every case. Full Newton
gains most from the edges at 20%: its first two steps met negative curvature after 2 and 3
products instead of 10, so its $\rho$ cross-talk stays at 0.042 (0.097 with the fixed budget at the
same work, after a peak of 0.64) and its model matches Gauss–Newton's, still behind L-BFGS (0.277
against 0.230). From the top at 2% the two kinds take the same steps to three digits, the
second-order part being negligible there, so Newton only pays 1.7 times more a product. Neither
budget solves the inner equations from the top: after a few steps the tolerance cycles through
0.48, 0.90 and 0.73, a step of 5 products whose preconditioned residual ends above 1 being followed
by a step of one product, which is a scaled gradient step.

**Reproduce:** `just hessian-disk <case>` for each of `{edges,top}_{2,20}_{lbfgs,gn,newton,psf}`
and `{edges,top}_{2,20}_{gn5,newton5}` (0.6–4.5 hours each on one to three threads) and
`disk_costs`; or the report's experiments
`hessian/disk-edges` and `hessian/disk-top` (`report/experiments/hessian/disk.py` reduces them).

## 2026-12-02 — LOH.1 run by SW4, a second code

**Question.** The solver's LOH.1 traces converge to 2–4% (L2) from the frequency–wavenumber
reference, and 1–2% larger (2026-11-30). Is that gap the solver's or the reference's? A
second, independent code run on the same problem and measured the same way would tell them
apart.

**Method** (`examples/loh1/sw4.sh`, `report/experiments/benchmarks/loh1-sw4.py`,
`report/experiments/benchmarks/loh1-codes.py`; the report's experiments
`benchmarks/loh1-sw4`, `benchmarks/loh1-sw4-fine` and `benchmarks/loh1-codes`). SW4 v3.0
(commit 13e6d43) solves the elastic wave equation in its second-order form with fourth-order
finite differences on the nodes [@sjogreen2012], in double precision, with super-grid layers
[@petersson2014] and optional finer grids near the top. `sw4.sh` clones it at the tag,
checks the commit and builds it with MPI, BLAS and LAPACK (on Debian `libopenmpi-dev
openmpi-bin liblapack-dev libblas-dev`; about a minute on 4 cores). It is under the GPL, so
it is built in git-ignored `data/loh1/sw4` and never committed. Built here, it gives its own
LOH.1 regression test's station to $2 \times 10^{-9}$. The inputs follow SW4's
`examples/scec/LOH.1-h50.in` and `loh.1-h50-mr.in`: the layer and the half-space as blocks;
on one grid a node on the interface with the moduli averaged harmonically and the density
arithmetically (`block vp=4630.76 vs=2437.56 rho=2650 z1=999 z2=1001`, as SW4's input has
it); with `refinement zmax=1000` the layer is a grid of half the spacing and the interface is
the grids' boundary. The source is SW4's `Gaussian` moment function with `freq` $= 1/\sigma$
and `t0` $= 6\sigma$: SW4 records displacement, so that is the velocity for a Gaussian moment
rate, which the reference holds. The last station's three components are turned to radial
and transverse, interpolated cubically to the reference's times and measured with
`loh1.py`'s functions. Runs: `mpirun --oversubscribe -np 4` with `OMP_NUM_THREADS=1` (four
OpenMP threads, or two ranks of two, were no faster).

**Results: SW4's layers need 60 points.** Its default super-grid layer is 30 grid points.
At 100 m the station's traces with 30 points differ from those with 60, in the same box, by
1.63 / 1.11 / 1.01% (L2, radial / transverse / vertical), and by 1.00 / 0.58 / 0.59% with
the sides 3 km further out. At 200 m, 30 points (6 km) differ from the box the test
describes (36 × 38 × 17 km) by 1.70 / 1.54 / 0.96%, and 15 points (3 km, the width of 30 at
100 m) by 16.6 / 9.7 / 11.2%. So it is the count of points that matters, not the width.
With 60 points, SW4's box is the part of ours inside its layers at 50 m (10 × 12 × 4 km),
with its layers outside: at 100 m that box's traces differ from a box 2 km wider on each
side by 0.04 / 0.02 / 0.03%, and from the box the test describes by
0.03 / 0.02 / 0.02%.

**Results: the grids** (radial / transverse / vertical, in percent; wall times on the cloud
container's 4 cores):

| Grid | Points | Steps | Time | Memory | L2 | EM | PM |
|---|---|---|---|---|---|---|---|
| 100 m | 5.4 M | 596 | 281 s | 1.0 GiB | 46.4 / 43.0 / 30.4 | 12.5 / 7.1 / 7.3 | 8.4 / 9.2 / 3.8 |
| 100 m, the box the test describes | 23.5 M | 596 | 1123 s | 4.0 GiB | 46.4 / 43.0 / 30.4 | 12.5 / 7.1 / 7.3 | 8.4 / 9.2 / 3.8 |
| 50 m | 16.3 M | 1192 | 1572 s | 2.9 GiB | 14.1 / 23.1 / 8.9 | 4.4 / 3.9 / 2.9 | 3.0 / 4.6 / 1.3 |
| 50 m in the layer, 100 m below | 9.3 M | 754 | 848 s | 2.0 GiB | 12.8 / 11.3 / 9.2 | 2.7 / 1.8 / 1.6 | 1.7 / 1.3 / 1.1 |
| 25 m in the layer, 50 m below | 33.0 M | 1507 | 5096 s | 6.3 GiB | 5.4 / 4.1 / 3.4 | 2.5 / 1.3 / 1.0 | 1.1 / 0.9 / 0.8 |
| *This solver,* 100 m | 0.87 M | | 18 s | | 29.6 / 20.2 / 18.5 | 10.4 / 4.2 / 4.7 | 4.6 / 4.0 / 3.0 |
| *This solver,* 50 m | 6.8 M | | 260 s | | 9.9 / 7.0 / 7.0 | 4.1 / 2.0 / 2.0 | 1.5 / 1.2 / 1.1 |
| *This solver,* 25 m | 54.2 M | 6654 | 2949 s | 4.6 GiB | 4.6 / 2.7 / 2.9 | 2.8 / 1.5 / 1.2 | 0.7 / 0.4 / 0.6 |

Memory is the four ranks' summed resident set, sampled every 2 s. At 100 m, 2.1 points per
shortest S wavelength by the solver's measure, neither code is in its range, and SW4's traces
are 11.6 / 6.1 / 2.9% smaller than the reference.

For SW4 too the interface decides the phase misfit. On one grid at 50 m, with a node on the
interface holding averaged moduli, its PM is 3.0 / 4.6 / 1.3% against the solver's
1.5 / 1.2 / 1.1%. With the layer on a grid of its own (50 m over 100 m) it is 1.7 / 1.3 /
1.1%, about the solver's, and its EM 2.7 / 1.8 / 1.6% is below the solver's 4.1 / 2.0 / 2.0%. At
its finest grid (25 m in the layer, 50 m below) mean EM 1.6 and PM 0.9%, against the
solver's 1.8 and 0.6% at 25 m: about as accurate.

**Results: the two codes against each other** (`benchmarks/loh1-codes`; L2 distances are
normalised by the reference's norm, as the misfits are):

- *Both are larger than the reference.* By the least-squares factor that scales the
  reference onto a trace, SW4 at its finest grid is 1.66 / 1.41 / 1.14% larger, and the
  solver at 25 m 2.16 / 1.57 / 0.77%. Extrapolated to zero spacing, the solver's limit (from
  33.3 and 25 m, as a second-order error) is 1.84 / 1.56 / 0.97% larger. SW4's (from its two
  refined grids) is 1.94 / 1.56 / 1.16% larger as a second-order error, and
  1.72 / 1.44 / 1.14% as a fourth-order one.
- *Their limits agree with each other better than with the reference.* They are
  2.49 / 2.53 / 2.15% apart (L2; 2.48 / 1.97 / 2.21% with SW4's taken as fourth-order),
  against 4.11 / 2.63 / 2.30% (the solver's) and 5.25 / 3.92 / 3.15% (SW4's) from the
  reference. SW4's limit is the less certain: its two refined grids differ by
  9.9 / 9.0 / 7.2%, against the solver's 2.0 / 1.6 / 1.5% between 33.3 and 25 m, so its
  grids are not yet where one order of error dominates.
- *At the finest grids they differ in their own ways*: 5.3 / 4.3 / 4.4% apart (L2) at 25 m,
  and 11.1 / 17.9 / 8.0% between the two codes' single 50 m grids. Their differences from
  the reference are alike only before the first arrival.
- *The reference holds a signal before any wave can arrive.* No wave can reach the last
  station, 10.2 km from the source, before 1.70 s (the half-space's P speed), and the
  convolved arrival starts at about 1.9 s. Before 1.8 s both codes record at most 0.001% of
  the reference's peak. The reference has a small pulse in all three components at the
  source's peak (0.2–0.4 s) and then a radial part below zero
  for more than a second, up to 1.05% of its peak (0.0157 m/s). The convolution spreads a
  sample by $\pm 6\sigma = 0.36$ s, so this is in the file. Before 1.8 s the reference holds
  1.56 / 0.51 / 0.31% of its norm, a floor under any code's L2 misfit.

**Results: cost.** SW4 at 25 m over 50 m: 33.0 M points, 1507 steps of 6.6 ms, 5096 s,
6.3 GiB (resident, four ranks), about 10 M point-steps a second. The solver at 25 m: 54.2 M
nodes, 6654 steps, 2949 s, 4.6 GiB, about 120 M node-steps a second in single precision.
SW4's scheme takes steps 4.4 times longer and its finer grid only where the layer is, so it
needs 7.3 times fewer point-steps, and is still 1.7 times slower.

**Decisions.** (1) The solver's LOH.1 limit is not its own alone: a second code tends to
traces as much larger than the reference, and the reference holds a signal where no wave
can be. Don't read an L2 misfit below about 4% there as either code's error. (2) SW4 runs
with 60-point super-grid layers (`LAYER` in `loh1-sw4.py`) in the box of our interior.
(3) The SW4 experiments and `loh1-codes` carry `solver = false` (a new manifest key in
`report.py`), so a change to `src` leaves them current; they depend on `loh1.py`, the
fetch and build scripts. (4) The section compares the codes; nothing in the solver changes.

**The cloud container.** A detached SW4 run (`setsid nohup`) died when the cloud session's
container was recycled at 02:05 UTC. Long runs there must stay attached to the session, under
2 h each; fitting SW4's box to our interior is what let the finest grid fit (85 minutes).

**Reproduce.** `examples/loh1/fetch.sh` and `examples/loh1/sw4.sh`, then `python3
report/report.py run benchmarks/loh1-sw4` (64 minutes on 4 cores),
`benchmarks/loh1-sw4-fine` (85 minutes, 6.3 GiB) and `benchmarks/loh1-codes` (seconds),
which reads the committed traces of `benchmarks/loh1`, `loh1-fine` and both SW4 experiments.

## 2026-12-02 — Error bars and cross-talk from the Hessian

**Question.** The maintainer's postulate for the Hessian (2026-12-01): its extra information
lets us draw better conclusions about parameter cross-talk and give error estimates for an
inversion. Can we put numbers on both for the disk of the previous entry, and do the error
bars hold against what the inversions actually did?

**Method** (`studies/hessian_posterior.rs`, `just hessian-posterior <case>`; the report's
`hessian/posterior-*`). The linearised Gaussian posterior [@buithanh2013; @zhu2016] on the
relative unknowns, $C = \sigma^2 L(\sigma^2 c\, L^T G L + I)^{-1} L^T$, with $G$ the
Gauss–Newton Hessian of the balanced L2 misfit, $L$ a white field on the whole 161 × 161 grid
smoothed by a Gaussian of 80 m (each parameter apart, cut at $5\sigma_s$) and read at the free
nodes, $\sigma = 0.1$, and $c = N/\eta^2$ for band-limited noise whose rms is $\eta$ times each
component's ($N$ = receivers × 2 · 25 Hz · 1.1 s), at $\eta$ = 1, 3, 10, 30 and 100%.
$L^T G L$ by a randomised Nyström approximation [@halko2011; @tropp2017]: blocks of 32
orthonormalised Gaussian vectors, products side by side, the shifted single-pass algorithm
(shift $10^{-6}$ of the largest product, since the products are single precision), each new
block held out first to estimate the trace left out; stop when that weighs under one degree of
freedom at 3% or at 768 products (every side) or 384 (top). Then per level: degrees of freedom
$\sum \lambda/(1+\lambda)$, pointwise standard deviation over the prior's, same-node
correlations, and at the start the resolution $R a = C c G a$ of the truth's anomaly, solved by
conjugate gradients on exact products preconditioned by the approximation (tolerance
$10^{-3}$); at L-BFGS's model (200 iterations, `_final`) the error in standard deviations. Full
against Gauss–Newton curvature along 16 eigenvectors. Cases `{edges,top}_{start,final}`, and
`{edges,top}_drawn`: L-BFGS towards a truth drawn from the prior itself ($\sigma$ = 0.04, so
that $v_p/v_s$ stays above 1.45 and the draw within the disk's time step), then as `_final`.

**What failed first.** A prior smoothed over 40 m left a tail no thousand products exhaust.
Smoothing restricted to the free nodes, or cut at $3\sigma_s$, left a floor of fine-scale
directions (the cut's side lobes). $R a$ read off the eigenpairs divides the tail's error by
small $\mu$ and came out 2.7 times too large at 1%; hence the conjugate gradients.

**Results** (target: within 200 m of the centre; at 30% unless said):

| Case | dof 30% / 100% | std $v_p$, $v_s$, $\rho$ | corr $v_p v_s$, $v_p\rho$, $v_s\rho$ |
|---|---|---|---|
| every side, start | 252 / 202 | 0.020, 0.011, 0.060 | 0.23, 0.01, 0.16 |
| every side, L-BFGS | 249 / 200 | 0.022, 0.010, 0.059 | 0.16, −0.02, 0.17 |
| top, start | 188 / 144 | 0.47, 0.44, 0.45 | 0.41, −0.60, −0.42 |
| top, L-BFGS | 228 / 180 | 0.050, 0.031, 0.100 | 0.32, −0.14, 0.02 |

- The approximation's bound on what it leaves out: 78 dof at 100% from every side (870 at
  30%, useless at 3%); top 68 and 761. So read the posterior at 30–100% and the lower levels as
  bounds. Products are single precision, so curvature below about $10^{-6}$ of the largest is
  round-off.
- Eigenvectors from every side: $v_s$ first, $v_p$ from rank 2, $\rho$ a tenth of them only from
  rank 29. From the top all three mix from rank 1.
- Error bars depend on the model: from the top $v_s$'s falls from 0.44 to 0.031 of the prior's
  between the start and L-BFGS's model, the disk in the model sending waves back up through the
  target.
- Predicted recovery $R a$ at 30% against L-BFGS at 20% contrast ($v_p$, $v_s$ error, $\rho$
  cross-talk): every side 0.40, 0.39, 0.074 against 0.25, 0.16, 0.045; top 0.70, 0.97, 0.61
  against 0.72, 0.74, 0.47. Right ranking, $\rho$ within a factor of two; smoother, so larger
  errors. Below 30% it breaks down: from the top at 1% vertical stripes, $v_p$ error 8.1.
- The disk's L-BFGS error at L-BFGS's model, top, 30%: rms 29 standard deviations for $v_s$,
  5.9 for $\rho$ (12 and 2.2 at 100%). The disk's sharp edge is all but impossible under the
  80 m prior, so this does not test the error bars. Every side at 30%: 10 for $v_p$, 15 for
  $v_s$, 0.84 for $\rho$.
- Drawn truths, rms of L-BFGS's error in posterior standard deviations over the target. From
  every side L-BFGS all but converges (relative error 0.0064 in $v_p$, 0.0065 in $v_s$): at 30%
  $v_s$ 0.28, $\rho$ 0.18, $v_p$ 0.12; at 10% $v_s$ 0.66 (0.87 within one); over the whole free
  region at 10% $v_s$ 1.7, where the approximation leaves out up to 1500 dof. From the top it
  doesn't (error 0.74 in $v_p$, 0.41 in $v_s$): at 100% $v_s$ 0.97, $\rho$ 0.61, $v_p$ 3.2
  (the broad $v_p$ anomaly L-BFGS barely touched); below 100% the errors stay and the error
  bars shrink. So the error bars bound the error of a converged inversion, and of an
  unconverged one only at the noise level that matches what it has resolved.
- Full against Gauss–Newton curvature: top within 1% along the first 8 eigenvectors at the
  start and all 16 at L-BFGS's model; every side at the start 0.46 along the first, 0.30–1.12
  over the 16.
- Cost: 768 products from every side (12,068 s on the M1 Max's ten threads, 14 s a product
  of 32 shots), about five times the 200 L-BFGS iterations; 384 from the top (15 s a product on
  two cloud threads).

**Decision.** Error bars and cross-talk are worth stating for the disk, at 30–100% noise. A
global low-rank posterior does not scale to Marmousi2 or Gullfaks (about ten thousand
resolved directions); there use local estimates from the Hessian between nodes or columns.

**Reproduce:** `just hessian-posterior <case>` for `{edges,top}_{start,final,drawn}` (2–8 hours
each), or the report's `hessian/posterior-edges-start` (Mac), `-edges-final`, `-top`,
`-drawn-top` and `-drawn-edges`.

## 2026-12-02 — Error bars and cross-talk on LOH.1, by depth

**Question.** The disk (previous entry) has no free surface, no survey on it and no layers.
What do the error bars and cross-talk look like on an earth-like section, and where does the
cross-talk sit?

**Method** (`studies/loh1_posterior.rs`, `just loh1-posterior loh1_true`; the report's
`hessian/posterior-loh1`). The disk's posterior on a 2D section of LOH.1 [@day2001] at the
true model, so no inversion comes first, the residual is zero and $G$ is the whole Hessian: a
1 km layer (4000, 2000 m/s, 2600 kg/m³) over a half-space (6000, 3464, 2700), 50 m grid, a
free surface, 16 vertical forces 500 m apart on it, $v_x$ and $v_z$ every 100 m between the
outermost (76 receivers), $f_0$ 3 Hz, 4 s, the data's band to 7.5 Hz. Free nodes: the whole
section inside the layers, 8 × 3 km (161 × 61 nodes, 29,463 unknowns). The prior: $\sigma =
0.1$, smoothed by 300 m (the shortest S wavelength in the layer is 267 m). Profiles average
the middle 4 km by depth; a "blob" is a change of one parameter shaped as the prior's
correlation at the section's middle, and its image $R a = L U D U^T e$ is read off the
approximation exactly. The shared machinery moved to `studies/posterior/`, and
`POSTERIOR_DEVICE=cuda` puts the products on a card (bit for bit the CPU's).

**Results** (at 30% noise unless said; standard deviations over the prior's):
- The approximation ran to its cap, 768 products, and kept 752. At 100% it holds 238 dof and
  leaves out at most 139; at 30% 358 and at most 1543. The held-out trace stalls near 3 from
  rank 600 (37.8 at 160, 6.5 at 416, 3.0 at 768). The 30% threshold, $2.0 \times 10^{-3}$,
  is $4 \times 10^{-7}$ of the largest eigenvalue (5023), below where the products' round-off
  should start. So 100% is firm, 30% errs large, and below it the approximation sets the
  numbers: the 1% and 3% profiles differ by at most 14% where data alone would give up to
  $\sqrt 3$.
- Error bars grow with depth and change at the interface. At 300 m: $v_p$ 0.06, $v_s$ 0.02,
  $\rho$ 0.06; $\rho$ 0.21 at 900 m. At 1.5 km 0.31, 0.14, 0.40; at 2.4 km 0.60, 0.45, 0.59.
  At 100%, $v_s$ 0.05 at 300 m and 0.67 at 2.4 km. $v_s$ is the best resolved at every depth;
  the first five eigenvectors are over 99% $v_s$ near the surface (surface waves), $v_p$
  joins by rank 13, all three mix from about rank 30.
- Correlations at a node: in the layer at most 0.32. Below the interface $v_p$–$v_s$ +0.60 at
  1.2 km, $v_p$–$\rho$ −0.33 to −0.43 from 1.4 to 2.6 km (−0.36 at 2.4 km). They strengthen
  at lower noise ($v_p$–$\rho$ −0.72 to −0.76 from 1.5 to 2.7 km at 3%), but there the approximation sets them.
  The anticorrelation is the P impedance: the data see least a change of $v_p$ and $\rho$ in
  opposite senses.
- Blobs: at 500 m all three return 0.99–1.00 with under 1% elsewhere. At 1.5 km $v_p$ 0.90,
  $v_s$ 0.98, $\rho$ 0.88, with 0.04 and 0.05 between $v_p$ and $\rho$. At 2.5 km $v_p$ 0.68,
  $v_s$ 0.80, $\rho$ 0.69; $v_p$ into $\rho$ 0.13 and back 0.13, $v_p$ into $v_s$ −0.08, $v_s$
  into $\rho$ 0.01. At 100% at 2.5 km 0.38, 0.53, 0.31. Near the section's bottom (2.8 km)
  recovery rises again: the blob is cut by the layers.
- Cost: 768 products in 11,757 s on gauss's GTX 1080, four at a time (15.3 s a product of 16
  shots); the same card ties gauss's twelve CPU threads on these small 2D grids.

**Decision.** Seen from the surface of a layered earth, the cross-talk that matters is
$v_p$–$\rho$ under the interface, not $v_s$–$\rho$ as on the disk. The report's section on
the Hessian states it (`sec:hessian:loh1`), read at 100% and, with care, 30%. A global
posterior here already needs more than 768 products at 30%, so larger sections go to local
estimates (`studies/local_posterior.rs`, the next entry), validated against these profiles.

**Reproduce:** `just loh1-posterior loh1_true` (3.3 h on a GTX 1080 with
`POSTERIOR_DEVICE=cuda POSTERIOR_STREAMS=4`), or the report's
`hessian/posterior-loh1`.

## 2026-12-02 — A run's set-up on a CPU

**Question.** The Plan tab's time estimate (`settings::estimate_time`) added 1 s and 0.18 µs a
node to every run for its set-up: the host's share of a GPU run's time outside its stepping
(2026-11-27, "The time step on a GPU"). It counted that for each run inside an inversion too.
The M3 review found that it doubled small runs' estimates: the sphere's synthetic inversion
was estimated at 28–29 s and took 15 s. What does a run on a CPU spend outside its stepping?

**Method.** On a cloud container's 4 shared cores (load 0.4–3.5), the release binary of
`7ca4104`. Each example ran twice in full, and twice with `duration = 0.01` (5–7 steps),
timed by the wall clock. A full run's time outside the stepping is its wall time less the
plan's cell updates over the last progress line's Mcell/s; that speed is printed as an
integer, so the result is good to about ±0.2 s on the 20–40 s runs. A short run's time, less
its few steps, is the set-up and the outputs. Short runs reach the whole section's 3.94 M and
19.3 M nodes (`marmousi2/marmousi2.toml`, `whole-true.toml`), too long to run in full here.
Then the sphere's synthetic pair as the FWI tab makes it (`settings::synthetic` with the
default truth): `run --shots` of the truth, then `invert` of the start, twice. And the
explosion's gradient against its own traces, twice.

**Results.**

| Run | Nodes | Wall, in full | Outside the stepping | Wall, 5–7 steps |
|---|---|---|---|---|
| `explosion-2d.toml` | 6.8 k | 0.555–0.559 s (13 Mcell/s) | 0.07 s | 0.061 s |
| `layered-2d.toml` | 19.5 k | 3.24–3.35 s (38–39) | 0.16–0.18 s | 0.062–0.072 s |
| `marmousi2-2d.toml` | 34 k | 3.82–3.91 s (42–43) | 0.12–0.13 s | 0.070–0.071 s |
| `explosion.toml` | 0.68 M | 4.78–4.86 s (77–79) | 0.12–0.16 s | 0.27–0.29 s |
| `layered.toml` | 1.35 M | 20.2–22.2 s (103–113) | 0.31–0.36 s | 0.44–0.47 s |
| `marmousi2-central.toml` | 1.39 M | 37.8–40.1 s (71–75) | 0.25–0.47 s | 0.38–0.44 s |
| `marmousi2/marmousi2.toml` | 3.94 M | | | 1.56–1.60 s |
| `marmousi2/whole-true.toml` | 19.3 M | | | 3.83–4.04 s |

The short runs' few steps take 0.06–0.1 s on the smaller 3D grids, 0.3 s on 3.94 M nodes
and about 1.2 s on 19.3 M. So the set-up is about 0.2 s on 0.68 M nodes, 0.3–0.4 s on
1.35–1.39 M, 1.3 s on 3.94 M and 2.7 s on 19.3 M: roughly 0.1–0.2 s plus 0.13–0.33 µs a
node. The dev container's Marmousi2 bench (2026-11-20) gives 0.3–0.4 s on the central part
and 1.8–1.9 s on the whole section's 3.94 M nodes. The review measured 0.13–0.24 s on four
of these examples on the same kind of machine.

The sphere's pair has 29,952 nodes, 213 steps, 2 shots and 5 iterations with the forward
wavefield rebuilt. The truth's shots took 0.39–0.46 s (34–41 Mcell/s) and the inversion
10.96–11.01 s. The review's 15.17 s and 0.59 s came with the machine busier (`layered.toml`
at 75–76 Mcell/s). The inversion's work is 72.6–79.6 forward runs ($4.6$–$5.1 \times 10^8$
cell updates). At the 34–41 Mcell/s its shots reached, that is 11.3–15 s of stepping alone,
so its 22 runs inside need next to no set-up: a grid this small steps slower, as 2D grids
do. The explosion's gradient took 16.2–16.9 s, 4.05–4.1 of its forward runs (4.0–4.1 s,
quiet).

**Decision.** A CPU run's set-up is now 0.2 s and 0.18 µs a node. The per-node figure is the
GPU entry's, inside the range measured here. A forward run on a GPU keeps 1 s and 0.18 µs a
node, and its 0.33 s start. An inversion's runs inside it are counted at the CPU's figure: on
a grid as small as the sphere's, that stands for its slower stepping. With the 3D speeds
measured here as a profile (71–113 Mcell/s at order 8), the estimates against what the runs
took:

| Run | Estimate | Was | Took |
|---|---|---|---|
| the sphere's inversion | 8.6–11.7 s | 26–29 s | 10.96–11.01 s |
| the sphere's truth, `--shots` | 0.52–0.59 s | 2.1–2.2 s | 0.39–0.46 s |
| `explosion.toml` | 3.6–5.5 s | 4.4–6.3 s | 4.0–4.9 s |
| the explosion's gradient | 14.9–26.0 s | 15.7–26.8 s | 16.2–16.9 s |
| `layered.toml` | 20.3–32.1 s | 21.1–32.9 s | 20.2–22.2 s |
| `marmousi2-central.toml` | 25.4–40.1 s | 26.2–40.9 s | 37.8–40.1 s |

The two that fall just outside, by 0.13 s and 0.02 s, ran at the profile's own extremes.
`settings::tests::times_the_sphere_inversion_as_it_took` holds the sphere's two rows.

**Reproduce.** In a scratch directory with `examples/marmousi2` and its `25m` linked in,
copies of the examples with `duration = 0.01`, and `vibe-rations plan` for the cell updates.
The pair is the FWI tab's two files (Download them), or `settings::synthetic` of
`examples/sphere-inversion.toml` with `settings::default_truth`. Run `run --shots --out
observed` of the truth, then `invert` of the start.

## 2026-12-03 — Local error bars: how much halo a window needs

**Question.** A global posterior is out of reach on Marmousi2 or Gullfaks. If only a window
and a halo around it are free, with the rest held at the truth, how large must the halo be
for the window's error bars to be the whole section's?

**Method** (`studies/local_posterior.rs`, `just local-posterior <case>`; the report's
`hessian/posterior-local`). LOH.1's section and posterior (previous entry), with free nodes a
500 m square window (11 × 11 nodes) at 0.5, 1.5 or 2.5 km depth in the section's middle and a
square halo of 0, 500 or 1000 m (clipped by the surface and the layers: 121 to 2601 nodes);
the prior is the whole prior read at those nodes. Nyström capped at 384 products (or three per
unknown). Compared: the window's mean standard deviation against the whole section's profile
at the same depths. Each product still runs over the whole section, so a window saves products,
not their cost (5.2–5.5 s a product on the M1 Max's ten threads).

**Results** (ratio of the window's standard deviation to the whole's; 100% noise, where the
whole is firm):

| Depth | Halo | Nodes | dof | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|
| 0.5 km | 0 | 121 | 13.6 | 1.47 | 1.49 | 0.65 |
| | 500 m | 806 | 46.9 | 0.88 | 0.93 | 0.77 |
| | 1 km | 1836 | 80.9 | 0.93 | 0.94 | 0.87 |
| 1.5 km | 0 | 121 | 7.0 | 0.99 | 1.15 | 0.60 |
| | 500 m | 961 | 39.2 | 0.73 | 0.82 | 0.67 |
| | 1 km | 2601 | 88.0 | 0.88 | 0.89 | 0.87 |
| 2.5 km | 0 | 121 | 4.2 | 0.86 | 0.88 | 0.76 |
| | 500 m | 806 | 19.3 | 0.81 | 0.83 | 0.83 |
| | 1 km | 1836 | 44.6 | 0.88 | 0.88 | 0.89 |

- The window alone errs both ways, by up to half: too wide where the prior ties it to
  neighbours the data pin down (shallow $v_p$, $v_s$), too narrow where neighbours held at the
  truth can no longer take up part of a change ($\rho$). A 500 m halo is not enough (at 1.5 km
  $v_p$ overshoots to 0.73). A 1 km halo, 1.7 of the prior's correlation lengths ($1/e$ at
  600 m), gives 0.87–0.94 at every depth.
- Both approximations err large: the whole leaves out at most 139 dof at 100%, and the 1 km
  halo at 0.5 km at most 49 against 81 held. So the last tenth is uncertain. At 30% the ratios
  are lower (the whole's error bars err large there): $v_s$ 0.92, 0.81, 0.71 with 1 km halos.
- A window with a 1 km halo took 384 products (2,000–2,150 s on the M1 Max), against the whole
  section's 768 and more.

**Decision.** Local estimates on Marmousi2 and Gullfaks use a halo of about two of the prior's
correlation lengths around each window, and read at 100% noise.

**Reproduce:** `just local-posterior local_1500` (and `local_500`, `local_2500`; about 1.7 h
each on the M1 Max), or the report's `hessian/posterior-local`, which needs
`hessian/posterior-loh1`'s profiles committed first.

## 2026-12-03 — Local error bars on Marmousi2's section

**Question.** Where no whole-section posterior is in reach, what error bars does a window of
Marmousi2 have at the true model, by depth, and does the previous entry's halo of two
correlation lengths still settle them?

**Method** (`studies/section_posterior.rs`, `just section-posterior <case>`). The central 6 km
of Marmousi2 cut to a 2D section at the true model (`examples/marmousi2/central-true.toml`:
five shots into 201 ocean-bottom receivers, 25 m grid, $\Delta t$ 2 ms), the water held. Free:
a 500 m square window (441 solid nodes) in the middle at 750, 1500 or 2500 m depth, with a
halo of 0, 1000 or 1500 m; the rest held at the truth. The prior is smoothed over 250 m, as
the starting models are (correlation $1/e$ at 500 m), $\sigma = 0.1$; Nyström capped at 384
products. Quoted: the window's mean standard deviation over the prior's. Each product runs
over the whole section: 5.5 s on the M1 Max's ten threads whatever the window, 1.7–1.9 h a
depth with its three halos.

**Results** (100% noise, where the 1.5 km halo leaves out at most 6 dof of 102–128 held):

| Depth | Halo | Nodes | dof | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|
| 750 m | 0 | 441 | 17.1 | 0.157 | 0.155 | 0.189 |
| | 1 km | 6262 | 89.9 | 0.129 | 0.118 | 0.359 |
| | 1.5 km | 11562 | 124.6 | 0.130 | 0.119 | 0.367 |
| 1500 m | 0 | 441 | 8.5 | 0.358 | 0.489 | 0.399 |
| | 1 km | 9292 | 97.3 | 0.330 | 0.491 | 0.743 |
| | 1.5 km | 14946 | 128.2 | 0.336 | 0.495 | 0.753 |
| 2500 m | 0 | 441 | 2.7 | 0.687 | 0.863 | 0.755 |
| | 1 km | 7575 | 47.1 | 0.711 | 0.877 | 0.844 |
| | 1.5 km | 13395 | 102.5 | 0.721 | 0.885 | 0.859 |

- The data say less with depth. The window holds 17, 8.5 and 2.7 dof, and its $v_p$ error
  bar grows from 0.16 to 0.69 of the prior's. At 2.5 km it is little better than the prior.
- As on LOH.1, the window alone errs both ways. At 750 m it overstates $v_p$ and $v_s$ by
  a fifth to a third and gives half of $\rho$'s error bar. At 1500 m $\rho$'s again doubles
  with a halo, while $v_p$ and $v_s$ move by under 8%. At 2500 m every error bar rises by
  2–14%.
- From a 1 km to a 1.5 km halo nothing moves by more than 2.2% at any depth. So two
  correlation lengths settle a window on Marmousi2 too.
- At 30% noise the pattern holds ($\rho$ 2.0–2.3 times the window alone's at 750 and
  1500 m, 1.1–1.2 at 2500 m), but the 1.5 km halo leaves out up to 68 of 197 dof: those error
  bars err large.
- Cross-talk with a 1 km halo, at 100%: $v_p$ and $\rho$ anticorrelate at every depth
  (−0.45, −0.33, −0.33), as under LOH.1's interface; $v_p$–$v_s$ 0.08–0.27, $v_s$–$\rho$
  none.

**Decision.** Local error bars on Marmousi2 take a 1 km halo, read at 100% noise. A window
alone is not an error bar for density at any depth.

**Reproduce:** `just marmousi2` for the model files, then `just section-posterior
marmousi2_1500` (and `marmousi2_750`, `marmousi2_2500`; about 1.9 h each on the M1 Max).

## 2026-12-03 — The second-order part between nodes about a small inclusion

**Question.** In the poster replication (2026-11-27) the second-order part between nodes,
about a small inclusion in place of the disc, is a pattern of lines along the inclusion's row
and column. What do the lines mean, and are they physical?

**Method** (`studies/hessian_matrix.rs`, `trials_inclusion`; the report's `hessian/inclusion`,
`report/experiments/hessian/inclusion.py`). The poster's survey in 2D with absorbing layers
($v_p$ 1500, $v_s$ 1000, $\rho$ 1000, an explosion and the receivers at 30 m depth, 1.65 s),
and a Gaussian inclusion ($\sigma$ = 12 m, +100 in each parameter) at 500 m depth. The matrix
along the column from 150 to 850 m every 10 m (71 nodes), at 8 and 32 Hz on 10 and 5 m grids.
$S = H - G$ between nodes at least two apart, as densities $X_{ab}\,\Delta t/h^4$. Its energy
(sum of squares) split by where the nodes lie: one within 60 m of the inclusion and the other
above or below it; and on the lines away from the inclusion (the other node more than 60 m
above it), by the upper node's parameter and by the inclusion's.

**Results** (shares of $S$'s energy between nodes):

| Case | Above | Below | Upper $v_p$ | $v_s$ | $\rho$ | At $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|---|---|
| 8 Hz, 10 m | 93.9% | 1.4% | 83.1% | 16.4% | 0.52% | 31.7% | 9.3% | 59.0% |
| 8 Hz, 5 m | 94.0% | 1.4% | 83.2% | 16.3% | 0.51% | 30.1% | 8.7% | 61.2% |
| 32 Hz, 5 m | 99.9% | $10^{-4}$% | 94.9% | 5.0% | 0.15% | 37.9% | 5.8% | 56.3% |
| 32 Hz, 10 m | 59.2% | 1.5% | 96.9% | 3.1% | 0.01% | 96.3% | 3.2% | 0.5% |

- The lines are double scattering weighed against the residual, which at the homogeneous
  start is the inclusion's echo. A wave scattered forward at a node above the inclusion and
  back at the inclusion arrives with the echo, so a change of velocity above it moves the
  echo. A path through a node below arrives too late, hence 1.4% below against 94% above.
- The upper node is $v_p$ (83%), some $v_s$, and almost no $\rho$: a change of $\rho$ at
  fixed velocities scatters nothing straight ahead (its P–P pattern,
  $\cos\theta - \frac{\lambda}{\lambda + 2\mu} - \frac{2\mu}{\lambda + 2\mu}\cos^2\theta$, is
  zero at $\theta = 0$). The shares at the inclusion follow the units: per relative change
  $v_p$ and $\rho$ backscatter alike, and per unit $\rho$'s 1000 kg/m³ is the smaller base.
- The lines reach the top of the column, far outside $G$'s band, and $G$ cannot hold them,
  since it has no residual. At 8 Hz they are bands of alternating sign (the wavelet's lobes),
  at 32 Hz thin.
- At 8 Hz the 10 m grid gives the 5 m grid's $S$ to a cosine of 0.9995 (5.6% in norm). At
  32 Hz on 10 m the cosine is −0.02 and the entries reach 31 times the 5 m grid's largest
  (45 times in norm): the grid's own, as for the disc, where 5 m held the 2.5 m grid's to a
  cosine of 0.98.

**Decision.** The report's Hessian section shows the four pictures and this reading. The
lines are physical at 8 Hz, and what the 32 Hz picture on 10 m shows is numerical.

**Reproduce:** `just hessian-matrix trials_inclusion` (11 minutes on four cloud cores), or
the report's `hessian/inclusion`.

## 2026-12-04 — Local error bars on Gullfaks's section

**Question.** The windows of "Local error bars on Marmousi2's section" on Gullfaks: the same error bars, and is 384
products enough when the halo holds tens of thousands of unknowns?

**Method.** As for Marmousi2 (`just section-posterior gullfaks_<depth>`), on the
maintainer's Gullfaks model at the true model (not in the repository; `GULLFAKS_CONFIG`
names its configuration): 501 × 150 nodes at 20 m, five shots, 451 receivers, $\Delta t$
2.3 ms. 500 m windows (625–650 solid nodes) at 750, 1500 and 2250 m, halos of 0, 1 and
1.5 km. The 1 km halo again at 768 products (`SECTION_HALOS=1000 POSTERIOR_RANK=768`).
12 s a product on the M1 Max; 3.9 h a depth at 384, 2.7 h for one halo at 768.

**Results** (100% noise; the window's mean standard deviation over the prior's; the 1 km
halo at 768 products, the others at 384; left out: the bound on missed dof):

| Depth | Halo | Nodes | dof | left out | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|---|
| 750 m | 0 | 650 | 15.6 | 0.07 | 0.161 | 0.252 | 0.223 |
| | 1 km | 11375 | 107.4 | 7.3 | 0.121 | 0.194 | 0.687 |
| | 1.5 km | 20300 | 154.7 | 59.5 | 0.125 | 0.199 | 0.715 |
| 1500 m | 0 | 625 | 10.5 | 0.07 | 0.181 | 0.665 | 0.326 |
| | 1 km | 15125 | 122.9 | 5.3 | 0.165 | 0.580 | 0.914 |
| | 1.5 km | 21700 | 160.7 | 53.2 | 0.171 | 0.597 | 0.934 |
| 2250 m | 0 | 650 | 8.6 | 0.02 | 0.304 | 0.577 | 0.428 |
| | 1 km | 10500 | 80.6 | 1.3 | 0.324 | 0.694 | 0.715 |
| | 1.5 km | 19075 | 141.9 | 17.7 | 0.335 | 0.725 | 0.731 |

- A window alone understates density's error bar three times over at 750 and 1500 m (3.1
  and 2.8 times with a 1 km halo) and 1.7 times at 2250 m: more than on Marmousi2 (1.9).
  It overstates $v_p$ and $v_s$ by up to a third at 750 m and understates them at 2250 m,
  as Marmousi2's deepest window did.
- $v_s$ is weakly resolved at 1500 m (0.58–0.67 of the prior's), though $v_p$ is at 0.17.
- With a halo the cross-talk drops at 750 and 1500 m ($v_p$–$\rho$ −0.45 to −0.28 and
  −0.57 to −0.18; $v_p$–$v_s$ 0.14 to 0.05 and 0.40 to 0.06). At 2250 m it stays
  ($v_p$–$v_s$ 0.58, $v_p$–$\rho$ −0.36): the window alone shows the deep coupling, not the
  shallow.
- The 1.5 km halo moves the 1 km halo's error bars by 2–5%, part of it its own truncation
  (it errs large). A 1 km halo settles Gullfaks's windows too.
- At 384 products the 1 km halo left out 3–19 dof at 100% (37–216 at 30%). Twice the
  products cut that bound by 60–70% but moved the dof by 1–4% and the error bars by about
  1% at 100% (1–6% at 30%; correlations unchanged). The bound overstates what is missing,
  and 384 products is enough at 100%.

**Decision.** Local error bars on Gullfaks, as on Marmousi2, take a 1 km halo and 384
products, read at 100% noise. Density needs its halo most: a window alone gives a third of its
error bar.

**Reproduce:** with the Gullfaks configuration and model files at hand, `GULLFAKS_CONFIG=<its
toml> just section-posterior gullfaks_1500` (and `gullfaks_750`, `gullfaks_2250`; about 4 h
each on the M1 Max), and the same with `SECTION_HALOS=1000 POSTERIOR_RANK=768` for the higher
cap (2.7 h each).

## 2026-12-05 — Dipping interfaces and MLAA

**Question.** The maintainer's 2018 proof of concept [@hagen2018mlaa] smooths a model given
cell by cell with morphological anti-aliasing (MLAA) [@reshetov2009]. It finds the stairs a
sloping edge leaves, guesses a straight edge through them, and blends each cell by the area
the guess cuts off. What does the staircase of a dipping interface cost the solver, and does
MLAA buy it back? And how does MLAA compare with what the solver can do when it knows the
geometry: each cell's exact share, or the band-limited step that flat layers get
[@mittet2017]? The report lists dipping interfaces as unmeasured.

**Method** (`studies/staircase.rs`, `studies/staircase/mlaa.rs`, `just staircase`). Three surveys in
2D, each against a far finer grid.

- *A planar interface* dipping 0–45° (2.5° steps to 10°): `common::plane`'s media (mild), or its upper medium on
  rock ($v_p$ 4500, $v_s$ 2600, $\rho$ 2600 kg/m³, compliances 6.6 times smaller: strong). A
  line force along the normal, 500 m above it, 10 Hz Ricker delayed $1.6/f_0$; 41
  two-component receivers on each of two lines parallel to the interface, 300 m above and
  below. The survey turns with the interface, so every dip is the same problem. Grids of 10
  and 5 m (4.6 and 9.2 points per S wavelength) against the band-limited step at 1.25 m.
- *The Hessian study's disk* (100 m radius, $v_p$ up and $v_s$ down by 2% or 20%), one
  vertical force at the middle of the top line, the four receiver lines; 10 and 5 m against
  1.25 m.
- *Marmousi2's central 6 km* from its 1.25 m sections, `marmousi2-2d.toml`'s survey at
  1.2 Hz: cell averages as `extrude` makes them, the 1.25 m sample at each node (a model given
  at the grid's own spacing), and MLAA of that; 25 and 12.5 m against cell averages at 2.5 m.

The samplings: at the nodes; MLAA as the 2018 code did it (Z shapes alone, runs of at most
five cells) and with every shape and length; each cell's exact share (the plane clipped, the
disk by 32 × 32 subsamples); and the band-limited step of the distance along the normal
(`band-normal`) or down the column (`band`, the step band-limited to the grid's square
passband). Cells mix density arithmetically and moduli harmonically. Every run of a case
steps at 0.8 of the finest grid's stability limit with the time error kept, so the time error
is common to all; the layers' speed and each spacing's optimised band are pinned too. For the
plane and the disk the misfit $\lVert a - b \rVert / \lVert b \rVert$ is of the scattered
field, the run less the background's alone on the same grid, which takes the direct wave's
own error out; for Marmousi2 it is of the whole traces.

**Results.** The references hold: cell shares at 1.25 m agree with the band-limited step
there to 0.15–0.28% (plane, mild), 0.4–1.3% (plane, strong) and 0.06–0.13% (disk), and the
step at 2.5 m is within 0.37–1.18% and 0.13–0.35%. Marmousi2's cell averages at 5 m are within 2.3% of 2.5 m.

The plane, mild contrast, the reflected field (upper line):

| Dip | 10 m: node | MLAA 2018 | MLAA | cell | band | 5 m: node | MLAA | cell | band |
|---|---|---|---|---|---|---|---|---|---|
| 0° | 18.2% | 18.2% | 18.2% | 7.5% | 5.3% | 4.4% | 4.4% | 2.0% | 2.4% |
| 2.5° | 24.1% | 23.4% | 8.6% | 8.6% | 5.9% | 11.8% | 3.5% | 3.3% | 2.0% |
| 5° | 24.1% | 22.7% | 8.9% | 8.6% | 6.0% | 11.3% | 3.3% | 3.3% | 2.1% |
| 7.5° | 24.7% | 22.8% | 9.0% | 8.7% | 6.0% | 5.1% | 3.4% | 3.1% | 2.1% |
| 10° | 23.5% | 20.2% | 9.8% | 8.6% | 6.0% | 3.3% | 3.8% | 3.2% | 2.2% |
| 20° | 11.9% | 11.6% | 11.6% | 8.9% | 6.5% | 4.7% | 4.9% | 3.6% | 2.6% |
| 30° | 14.6% | 14.3% | 14.3% | 10.1% | 7.8% | 4.4% | 5.0% | 4.0% | 3.1% |
| 45° | 15.8% | 18.1% | 18.1% | 10.9% | 8.9% | 3.6% | 4.2% | 4.3% | 3.5% |

The same, strong contrast (six dips):

| Dip | 10 m: node | MLAA 2018 | MLAA | cell | band | 5 m: node | MLAA | cell | band |
|---|---|---|---|---|---|---|---|---|---|
| 0° | 19.9% | 19.9% | 19.9% | 8.3% | 4.4% | 4.8% | 4.8% | 4.6% | 4.0% |
| 2.5° | 24.2% | 23.7% | 11.5% | 11.7% | 6.2% | 11.7% | 5.8% | 5.7% | 2.9% |
| 5° | 23.7% | 22.8% | 12.4% | 12.2% | 7.4% | 6.7% | 5.8% | 5.6% | 2.1% |
| 7.5° | 20.1% | 18.9% | 12.8% | 12.4% | 7.3% | 3.3% | 5.7% | 5.6% | 1.9% |
| 10° | 15.3% | 17.5% | 13.8% | 12.3% | 7.1% | 3.7% | 6.3% | 5.7% | 2.2% |
| 30° | 15.1% | 16.9% | 16.9% | 14.2% | 10.9% | 5.8% | 7.4% | 6.9% | 5.1% |

Against the cell shares at 1.25 m as the reference instead, every misfit moves by at most
1.2 points (0.4 at the mild contrast), and only near-ties (within 0.1 points) change order.

The transmitted field's misfits are a tenth of these, in the same order.

- The stairs cost most where their steps are a wavelength long or longer. On 10 m every dip
  from 2.5° to 10° (steps of 57–229 m, the S wavelength at the band's top 46 m) gives
  23.5–24.7% at the mild contrast (15–24% at the strong). On 5 m the steps are half as long and the cost falls between 5° and 7.5° (57 and
  38 m): 11–12% at 2.5–5°, 3–7% from 7.5°. Shorter steps act together as a smooth layer
  (12–16% on 10 m from 20°).
  Flat, or at 45°, the stairs are regular and put the interface in the wrong place: its
  reflection comes 2.0 and 1.2 ms late on 10 m (flat, it acts midway between the nodes, 2 m
  below where it lies, as "A planar interface" found).
- MLAA helps only at shallow dips, and only without the 2018 code's limit on a step's
  length. A step is $1/\tan\theta$ cells long whatever the spacing: 5–6 cells at 10°, 11 at
  5°, 23 at 2.5°. Below 10° the limit of five cells leaves the stairs as they are (within
  1–2 points of them), and without it MLAA gives what the exact shares give, to 0.5 points:
  24% to 9% on 10 m, 5–12% to 3.3–3.5% on 5 m (mild). Elsewhere it changes nothing (it keeps
  flat edges; 20–30°) or makes things worse: 15.8% to 18.1% at 45°, and on 5 m from 10° by up to
  0.6 points. With the limit cutting through the 10° steps (runs of 5 and 6 cells), on 5 m the
  partial blend is worse than none (6.0% against 3.3%). Its shares are close to the exact ones (an rms error of 0.02–0.09 of a cell at
  5–30°, against the stairs' 0.23–0.28: `staircase_shares_by_dip`), but that is not what the
  waves see: what is left repeats with the stairs and diffracts as they do.
- At the strong contrast MLAA halves the stairs' error on 10 m below 10° (24% to
  11.5–12.8%) but gains little at 10° (15.3% to 13.8%), and the 2018 version loses there
  (17.5%). On 5 m it helps at 2.5° (11.7% to 5.8%) and is worse than the stairs from 7.5°
  (5.7% against 3.3%, and 6.3% against 3.7% at 10°). So are the exact cell shares on 5 m
  (5.6–6.9% against 3.3–5.8%): averaging cells across that contrast costs more than the
  stairs once the steps are short.
- The band-limited step is the best at every dip on 10 m, 28–78% below the stairs at either
  contrast and 31–46% below MLAA without the limit at the shallow dips, and on 5 m but for the mild flat interface (cell shares 2.0%) and 45°, where the
  stairs tie it. Along the normal or down the column makes no difference that matters (0.2
  points at most). At the strong contrast, which the solver's flat layers cell-average
  (`MAX_STIFFENING`), it still beats the cell shares at every dip, though its overshoot
  stiffens the rock beside the interface: the dipping cases' reference had to step 22%
  shorter. Whether `MAX_STIFFENING` is too cautious is open.

The disk, the backscattered field (top line; the other three lines' misfits are 3–8 times
smaller):

| Contrast | 10 m: node | MLAA | cell | band | 5 m: node | MLAA | cell | band |
|---|---|---|---|---|---|---|---|---|
| 2% | 9.2% | 7.4% | 3.2% | 2.6% | 3.3% | 2.6% | 0.48% | 0.26% |
| 20% | 12.2% | 11.7% | 5.8% | 4.8% | 4.2% | 3.7% | 1.6% | 1.1% |

- The node-sampled disk scatters 9–12% unlike a disk at 10 m. The band-limited step cuts
  that 2.5–3.5 times on 10 m and 4–13 times on 5 m; MLAA by 4–21%. The 2018 limits make no
  difference on 10 m, where a circle ten cells across has no long runs; on 5 m they leave
  3.0% and 4.4%.

Marmousi2, the whole traces:

| Spacing | node | MLAA 2018 | MLAA | cell |
|---|---|---|---|---|
| 25 m | 22.4% | 21.8% | 21.7% | 17.4% |
| 12.5 m | 12.8% | 12.6% | 12.6% | 9.0% |

- Cell averages beat the samples at the nodes by 5.0 and 3.9 points, and MLAA wins back 0.6
  and 0.2 of them. What a model at the grid's own spacing gets wrong is mostly thin layers it
  misses and flat interfaces it misplaces, and MLAA sees neither.

**Decision.** MLAA is not taken into the solver or `extrude`. Where the geometry is known, the
band-limited step beats it at every dip and spacing tried; where a model is finer than the
grid, cell averages beat it. It helps only a model given at the grid's own spacing (as the
Gullfaks model is given) where it dips less than about 10°, where the stairs cost most, and
only if a step may be as long as the stairs are: there it brings the stairs' error to the
exact shares'. Spheres
(`[[model.sphere]]`) are still sampled at the nodes. Band-limiting their edge as layers are
would cut a sphere's scattered-field error 2.5–13 times (the disk), a change to `src` left for
after the report's rerun. The same step along the normal would serve dipping layers.

**Reproduce:** `just staircase` (about 3.5 hours on four cloud cores; one case of the plane
takes 12–21 minutes, `STAIRCASE_CONTRAST=mild STAIRCASE_DIPS=10 just staircase
staircase_by_dip`; `STAIRCASE_DIPS` takes any dips, and the default leaves out 2.5° and 7.5°,
run on 7 December, two hours for both contrasts). Marmousi2's test reads traces 4800–9600 of `just marmousi2`'s 1.25 m
SEG-Y files from `data/marmousi2-central/{vp,vs,density}_central.segy`.

## 2026-12-08 — LOH.1 against a second reference

**Question.** The solver's LOH.1 traces and SW4's both converge to 2–4% (L2) from the
organisers' frequency–wavenumber reference, 1–2% larger, and the reference holds a signal
before any wave can arrive (2026-12-02). Is the gap the reference's, and if so what is left
for each code? The SPICE code validation's LOH.1 reference (used by [@duru2020], who show
their traces against it only as figures) would be a second one, but its site (SISMOWINE)
refuses connections from the cloud and SeisSol's LOH.1 example holds receivers and a source
but no reference traces. So we computed one.

**Method** (`examples/loh1/axitra.sh`, `report/experiments/benchmarks/loh1-axitra.py`,
`loh1-stations.py`; the report's experiment `benchmarks/loh1-axitra`). Axitra
[@cotton1997], Coutant's discrete-wavenumber code for point sources in flat layers, at commit
dffdef9 (4 September 2024, after the release that fixed an amplitude normalisation). It is
GPL, so it is cloned and built in git-ignored `data/loh1/axitra`, with `-O2` rather than its
Makefile's `-Ofast`. Its program `axitra` writes the displacement's spectrum for six
elementary moment sources at complex frequencies $2\pi f - i\pi a/T$; the experiment
multiplies the first (Mxy + Myx) by $M_0$ and the Gaussian moment rate's spectrum, sums the
frequencies with an FFT, undoes the damping, and turns $x$, $y$ and $z$ (Axitra's $z$ points
up) to radial, transverse and vertical, in double precision at the committed traces'
samples. LOH.1: the layer and half-space with $Q = 10^{10}$, the record $T = 32.8$ s, up to
25 Hz (the source's spectrum is $10^{-13}$ of its peak at 20 Hz), a period across of 400 km
and $a = 2$: 1.6 s on 4 cores. `benchmarks/loh1` and `loh1-fine` now also keep every
station's traces (`stations.csv`, from `loh1-stations.py`), so the solver is compared at 1 to
10 km, not only at the last station.

**Results: Axitra is right.** In a homogeneous full space it matches Aki & Richards' (4.32)
for Mxy, differentiated in time with the near-field integral in closed form, to 0.07% of each
station's largest component at 2.2 and 10.2 km (the sign of its first elementary source is
$+M_0$ for $M_{xy} = +M_0$; its $z$ is up). With a period across of 600 km, $a = 3$, or a
48 s record, its LOH.1 traces move by at most 0.1%. The convergence tolerance (`rerr`,
$10^{-4}$ in `parameter.f90`) was not varied.

**Results: the organisers' reference is late and small** (at 10 km; radial / transverse /
vertical, as the experiment computes them from the committed 16 ms samples):

- Against Axitra the organisers' traces are 1.88 / 1.51 / 1.19% smaller (least-squares
  factor) and differ by 5.0 / 3.8 / 3.1% (L2).
- Most of that is a delay of 1.8 / 2.0 / 1.9 ms, a quarter of the file's 8 ms sampling, and
  a factor of 0.982 / 0.985 / 0.988: Axitra delayed and scaled by them is within 3.1 / 1.3 /
  1.3% of it. The radial rest is mostly the signal before the first arrival: before 1.8 s,
  the earliest arrival, the reference holds 1.56 / 0.51 / 0.31% of its norm, and Axitra
  0.003 / 0.002 / 0.004%.
- The raw file alternates in sign sample by sample from its first rows (a ringing at its
  Nyquist frequency); the convolution with the source removes that, so what remains before
  the arrival is lower in frequency.

**Results: SW4 lands on Axitra.** With 25 m in the layer and 50 m below, SW4 is within
0.74 / 0.69 / 0.56% of Axitra (L2), its amplitudes within 0.02%. Its two refined grids
extrapolated for its scheme's fourth order come within 0.42 / 0.41 / 0.29%. On one 100 m
grid it is 46 / 45 / 30% off, so its coarse grids are not in their asymptotic range.

**Results: the solver has a first-order part.** Against Axitra at 10 km, 50 m: 11.4 / 9.3 /
8.7%, 33.3 m: 6.8 / 5.6 / 5.5%, 25 m: 4.8 / 4.0 / 4.0% (L2). Extrapolated from 33.3 and 25 m
for a second-order error (as `loh1-limit` does): 2.4 / 1.9 / 2.1%. From 50, 33.3 and 25 m for
first- and second-order errors together: 0.98 / 0.41 / 0.59%, and at most 0.98% at every
station (fourth order in place of first leaves 1.6–2.7% in the vertical). So a part of the
error falls only as the spacing does. The free surface is the likely source: Lamb's problem
converges at 1.1–1.5 with the mirror, and the vertical receivers on the surface read $v_z$
from about $0.34h$ below. At the nearest station the vertical misfit halves with the spacing
(6.5% at 50 m, 3.3% at 25 m), and the slope-continued mirror (`slope50`) brings 6.5% to 3.5%
there while leaving the horizontals as they are.

**Results: by offset** (L2 against Axitra at 25 m, 1 to 10 km): radial 0.37, 0.60, 1.03,
1.28, 1.59, 2.00, 3.20, 3.44, 4.35, 4.78%; transverse 0.55 to 3.95%; vertical 3.1–5.6% at
every station, with no trend. The horizontal error grows about linearly with offset, as a
phase error does; the vertical one is the surface's reading. At 50 m the radial goes from
1.2 to 11.4%.

**Decisions.** (1) The organisers' LOH.1 file is a delayed and scaled version of the true
traces, with a signal before the arrival: misfits to it below about 3–5% (L2) measure the
file, not a code. The report keeps those misfits, beside the misfits to Axitra.
(2) Extrapolate the solver's LOH.1 traces with a first-order term: a second-order limit
leaves 2% of first order, most likely the free surface's. (3) Nothing in the solver changes
here. The likely source is the known kink of the even mirror (`surface_slope`,
2026-11-23), not yet isolated: the same three grids with `surface_slope` would test it.

**Reproduce.** `examples/loh1/axitra.sh` (needs gfortran; seconds), then `python3
report/report.py run benchmarks/loh1-axitra` (seconds), which reads the committed traces of
`benchmarks/loh1`, `loh1-fine` (including `stations.csv`), `loh1-sw4` and `loh1-sw4-fine`.

## 2026-12-09 — The browser's threads by the run's size

**Question.** Decision D13 of the web page's roadmap: should the page choose how many threads
its solver runs on, and by what? The roadmap proposed one thread for 2D runs and small grids,
else $\min(\text{cores}, \lceil n_z/16 \rceil)$, written before the updates went in bands
(2026-11-25): a step's tasks are now $\lceil n_y/4 \rceil$ bands in 3D and
$\lceil n_z/16 \rceil$ blocks of rows in 2D (`solver::tasks`).

**Method.** The built page in headless Chromium (Playwright) on the cloud container's four
cores, cross-origin isolated, with `?threads=1`, 2 and 4; each configuration's duration made
20 s, Live pictures off (chunks of half a second, no pacing), and the speed line read after 7 s
(Mcells/s over the last 4 s). Order 8, the examples' and the page tests' fixtures, and
`tiny.toml` and `layered-2d.toml` on larger grids.

| Grid | Nodes | 1 thread | 2 threads | 4 threads |
|---|---|---|---|---|
| 2D 61 × 41 (`two-layers-2d`) | 2.5 k | 47 | 5 | 4 |
| 2D 101 × 67 (`explosion-2d`) | 6.8 k | 53 | 10 | 9 |
| 2D 161 × 101 (the fixture's `explosion-2d`) | 16 k | 66 | 23 | 20 |
| 2D 241 × 81 (`layered-2d`) | 20 k | 67 | 27 | 23 |
| 2D 481 × 161 | 77 k | 45 | 52 | 62 |
| 2D 961 × 321 | 308 k | 51 | 73 | 110 |
| 2D 1921 × 641 | 1.23 M | 53 | 97 | 197 |
| 3D 36 × 32 × 26 (`sphere-inversion`) | 30 k | 28 | 24 | 25 |
| 3D 41 × 29 × 29 (`golden`) | 34 k | 26 | 22 | 25 |
| 3D 41 × 41 × 31 (`tiny`) | 52 k | 29 | 27 | 32 |
| 3D 61 × 61 × 41 | 153 k | 31 | 41 | 53 |
| 3D 81 × 81 × 51 | 335 k | 26 | 44 | 68 |
| 3D 101 × 81 × 61 | 499 k | 15 | 39 | 70 |
| 3D 101 × 101 × 67 (`explosion`) | 683 k | 13 | 32 | 65 |
| 3D 129 × 129 × 81 (`layered`) | 1.35 M | 8 | 13 | 24 |

**Results.** Sharing a step out costs a fixed amount per band handed between WebAssembly's
threads, about as much as tens of thousands of nodes' updates: the 2D examples ran 3 to 10
times slower on four threads than on one, and 3D grids of 30–52 thousand nodes no faster.
From 77 thousand nodes (2D) and 153 thousand (3D) up, threads won, and a large 2D grid gains
as much as a 3D one (1.23 M nodes: 3.7 times on four). Thirteen thousand nodes a thread didn't
pay (`tiny` on four), nineteen thousand did (the 77 k 2D grid on four). The larger 3D grids'
speeds fall with size on every count (`layered.toml` 8–24 Mcells/s, where a 10-core Mac's
browser reached 234 on the explosion), likely the shared cloud machine's caches; not traced,
and the comparison between counts stands. Starting a worker took 330–520 ms, page load
included, on every count.

**Decision.** A run under 65,536 nodes takes one thread and the single-threaded build,
2D or 3D; a larger one $\min(\text{cores}, \text{tasks}, \text{nodes} / 16\,384)$
(`web/src/lib.rs`, `threads`); and the page starts its worker again when a configuration
wants another number, posting the set-up to it at once. Not "2D on one thread": every 2D
example is under the line anyway, and a large 2D grid needs the threads. The cap per thread is
for machines with many more cores than four, where a run just over the line would otherwise be
spread as thin as the small ones above; it was not measured on one.

**Reproduce.** `cargo build --release`, `bash web/build.sh`, then
`node web/e2e/speeds.mjs <configs>` (`THREADS=1,2,4`, `SECONDS=7`); the larger grids are
`web/e2e/fixtures/tiny.toml` and `examples/layered-2d.toml` with `points` changed.

## 2026-12-09 — A burst of new connections on the run server

**Question.** `vibe-rations serve` sometimes left a file of a page load unanswered until
another connection closed: a stalled `page.goto` in `web/e2e/server.test.mjs`, and about one
first load in four on a fresh server (12 of 40 in the M3 review, 2026-12-02). That review
logged tiny_http 0.12.0's pool and found the cause: it runs each connection on a thread for
as long as the connection stays open, wakes an idle thread for each new one, and counts a
thread woken but not yet run as idle, so `TaskPool::spawn`, which queued a connection
whenever the count was above 0, could queue one with a wake-up that reached nobody. Does
starting a thread whenever `waiting_tasks <= queue.len()` (each queued connection has
claimed one of the threads counted) end it, and is vendoring the crate the smallest way to
get it?

**Method.** (1) The alternatives, read from their published crates: tiny_http 0.12.0 is the
latest release; tiny_http_dh 0.12.4, a fork, has the same test in its `dispatch`, with a cap
of 64 threads and a queue of 256 that refuses connections beyond it, among changes to some
twenty files; teeny-http 0.12.2 keeps upstream's test; tiny_http_fork 0.12.18 rewrote its
pools (not read further). (2) A regression test,
`tests/remote.rs`'s `a_burst_of_new_connections_is_answered_at_once`: a fresh server (four
idle threads), 16 connections opened from one thread as fast as it can, then a GET of
`/api/info` on each, all answered within 2 s; 60 servers a run. (3) First page loads as
`server.test.mjs` makes them, with nothing warming the server: a fresh `serve --listen
127.0.0.1:0`, a fresh headless Chromium, `page.goto(url + "?example=explosion")` given
15 s, then "Ready to run"; 40 loads with upstream's pool and 40 with the fix, alternating,
on four idle cores of a cloud container.

**Results.**

| | upstream's pool | fixed |
|---|---|---|
| bursts of 16 with connections unanswered after 2 s | 47 and 52 of 60 (1–12 of 16 each) | 0 of 600 |
| slowest burst answered | — | 16 ms alone; 22–55 ms in the whole `remote` suite; 94 ms beside eight busy loops on four cores |
| first page loads stalled | 8 of 40 | 0 of 40 |
| `server.test.mjs` runs failed, without its warm-up | 3 of 6 (4 of 54 pages) | 0 of 9 |

The test's 600 bursts are ten runs: three alone, three beside the busy loops, four in the
whole `remote` suite, whose other tests run simulations meanwhile. The slowest bursts of
those four weren't recorded; eight runs of the suite since, in review and after its fixes,
gave 22.3, 33.7, 36.6, 38.4, 40.4, 43.0, 52.1 and 54.7 ms, and seven more of the test alone
4.5–9.2 ms. A stalled load never
recovered within its 15 s, nor a page of `server.test.mjs` within `page.goto`'s 60 s. That
test had warmed the server's pool before each page since 2026-12-02, opening 16 connections
one at a time, each once the one before was answered; the last line ran it without that.

**Decision.** Vendor tiny_http 0.12.0 (`vendor/tiny_http`, through `[patch.crates-io]`)
with that one line changed: the fork fixes it too, but its cap and refusing queue change
behaviour this fix doesn't need. `just lint` fails if `Cargo.lock` takes tiny_http from a
registry, since a `[patch]` that stops matching is dropped with only a warning.
`server.test.mjs` loads its pages cold, as a visitor does, without the warm-up.

**Reproduce.** `cargo test --release --test remote a_burst_of_new_connections -- --nocapture`;
for upstream's pool, put `== 0` back in `vendor/tiny_http/src/util/task_pool.rs`'s
`TaskPool::spawn` (a run then takes 1–2 minutes, two seconds for each burst that stalls).
For page loads, the loads of method (3) against `target/release/vibe-rations` built each way,
and `node --test --test-force-exit web/e2e/server.test.mjs` with `VIBE_RATIONS_BIN` naming
either build.

## 2026-12-09 — Attenuation: a visco-elastic medium

**Question.** The earth attenuates, the codes LOH.1 is compared with are tested on LOH.3,
which has $Q$, and the solver had none. The maintainer's lead: the absorbing layers already
keep a memory variable for each derivative and step it by a recursion. Does the same
recursion carry a visco-elastic medium, how exact is the result, what does it cost, and can
the GPUs step it bit for bit like the rest?

**Method** (`src/attenuation.rs`; `Relaxation::update` in `src/solver.rs`; `relax` in
`src/cuda/kernels.cu`). A generalised standard linear solid [@emmerich1987; @moczo2007]: a
modulus relaxes through $L$ mechanisms,

$$
M(\omega) = M_U \Big[ 1 - \sum_{l=1}^{L} Y_l\, \frac{\omega_l}{\omega_l + i\omega} \Big],
\qquad \frac{1}{Q(\omega)} = \frac{\operatorname{Im} M}{\operatorname{Re} M},
$$

with $M_U$ the unrelaxed modulus, the relaxation frequencies $\omega_l$ spread evenly in
$\log\omega$ over the band a run carries and the weights $Y_l$ fitted so that $Q$ is nearly
constant there (the fit and the choice of frequencies as [@petersson2012] take them). In time
each mechanism is a memory variable, $\dot\zeta_l = -\omega_l \zeta_l - Y_l\,\omega_l\,\dot
e$, and $\dot\sigma = M_U(\dot e + \sum_l \zeta_l)$. What was decided, and why:

- *The step is the layers' recursion with other coefficients.* With the strain rate $d$ held
  over a step and the memory's mean taken by the trapezoid rule, $\psi_l \leftarrow b_l \psi_l
  + a_l d$ and $\sigma \leftarrow \sigma + \Delta t\, M_U (k\, d + \sum_l \psi_l)$, with $b_l =
  (2 - \omega_l \Delta t)/(2 + \omega_l \Delta t)$: `cpml::update`'s form. The layers' own
  coefficients (the memory at the step's end, $k = 1$) are first order in $\Delta t$: in a 1D
  prototype they attenuated 2–6% too little at 0.9 of the stability limit, the midpoint form
  within 0.6%. With the trapezoid's $b_l$ the stepped modulus is *exactly* the one above at
  the frequency $(2/\Delta t)\tan(\omega \Delta t/2)$ (`attenuation::stepped_frequency`), so
  the scheme's own medium is known in closed form and the tests below can ask for more than
  an order of accuracy.
- *Bulk and shear moduli relax apart*, $Q_\kappa$ from the model's $Q_p$ and $Q_s$ (a negative
  one is refused; a layer without `qp` loses nothing in its bulk modulus, one without `qs`
  nothing in shear). The memory is kept on strain rates, after the layers' correction: the
  dilatation, two deviators and three shears, six arrays a mechanism on the grid without its
  halo. A relaxation then commutes with its modulus, which in the 1D prototype made the
  adjoint the same step run backwards to round-off (dot product 1.000000000000000 with $Q$
  varying from node to node) and the gradients match differences to $10^{-8}$. That is for
  the next phase; nothing of it is in the code yet.
- *The weights are a cubic in $1/Q$ with one set of coefficients for the whole model*, so a
  node stores $1/Q$ of each modulus and nothing per mechanism but its memory. One linear
  least squares for all $Q$ from 5 up (Emmerich and Korn's equations at $2L - 1$ frequencies,
  each divided by its $1/Q$). A single shape scaled by $1/Q$ (the $\tau$ method) was 10–13%
  off in $Q$ at $Q$ from 100 to 1000; the cubic is within 0.1% of weights fitted for each $Q$
  by itself. Mechanisms closer than about 3.2 times apart get weights of both signs, and a
  negative one amplifies: refused (a decade holds three, two decades five).
- *The model's speeds are those at a reference frequency* (`[attenuation]
  reference_frequency`, by default the sources' dominant one), as a medium that attenuates
  must disperse; the time step follows the unrelaxed speeds, a few percent faster.
- *On a free surface* $\sigma_{zz} = 0$ fixes $\partial_z v_z$: with the memory as it
  stands, the one value that leaves this step's change of $\sigma_{zz}$ nothing. Without
  loss it is the elastic one.
- *A model without `qp` or `qs` takes the code it took*, bit for bit, and holds no array more.
- *On a GPU* the stress update is another kernel (`relax`), so the elastic kernel is the
  same tokens as before; the two share the derivatives and the layers through a macro. The
  mechanisms' memory and five arrays of $1/Q$ are on the device with the fields.

Gradients, the Born run, the Hessian and inversions refuse a model that attenuates
(`attenuation::refused`): the adjoint with memory, and the free surface's part of it, are
the next phase.

**Results.**

*The fit.* Three mechanisms over two decades hold $Q$ within 4.8% of the model's (6.2% at
$Q = 5$), 2.4% over one decade; `plan` and `run` print it (`loss`).

*Elastic runs are unchanged*: `explosion.toml`, `layered-2d.toml` and `layered.toml` write
main's files byte for byte, at the same speed. A model whose $Q$ is infinite, sent through
the relaxation's arithmetic, stays within $4.9 \times 10^{-7}$ of the elastic run.

*Closed forms* (`tests/common/attenuating.rs`, `tests/physics.rs`): by the correspondence
principle the elastic solutions at each frequency with complex speeds, summed over
frequency, and the speeds those of the *stepped* moduli. A trace's frequency $f$ meets the
moduli at $f/\sqrt{1 - (\pi f \Delta t)^2}$ once the time error is removed. At the default
scheme, $Q_p = 50$ and $Q_s = 25$:

| | with $Q$ | the same test without | the elastic solution against it | moduli not stepped |
|---|---|---|---|---|
| explosion, pressure and velocity | 0.004–0.007% | 0.005–0.007% | 4.8–10.3% | 0.016–0.032% |
| point force, three components | 0.002–0.008% | 0.001–0.005% | 7.9–19.1% | |

So the attenuated runs are as exact as the elastic ones, and the step's own frequency warp
is measurable: leaving it out costs four times the misfit. Plane waves through $Q_p = 60$,
$Q_s = 30$, from the spectral ratio and phase between two planes:

| | 5 Hz | 10 Hz | 20 Hz |
|---|---|---|---|
| $Q_p$ measured (the mechanisms') | 57.88 (57.85) | 61.31 (61.30) | 61.29 (61.24) |
| $Q_s$ | 28.71 (28.72) | 30.64 (30.64) | 30.75 (30.74) |
| P phase speed, m/s | 1992.13 | 2000.02 | 2006.33 |
| S phase speed, m/s | 1145.85 | 1155.02 | 1162.32 |

$Q$ within 0.1% of the mechanisms' and 4.3% of what was asked, the speeds within $4 \times
10^{-5}$ of the mechanisms'. A 9.4 s run of water over soft sediments under a free surface
drains to $3.2 \times 10^{-7}$ of its peak ($9.6 \times 10^{-7}$ without $Q$).

*Cost.* On $120^3$ nodes with three mechanisms 2.0 times the time and 1.95 times the memory
of the elastic run (the memory plan counts it exactly: 18 arrays on the interior and 5 padded
ones beside the elastic 17); each mechanism more is six arrays.

*On the GPU's kernels.* Compiled as C for the CPU (`cuda::Host`) and as OpenCL C by a real
driver (PoCL, on the CPU), the kernels leave the solver's fields, layers' memory, mechanisms'
memory and traces bit for bit in three cases: water over rock under a free surface, a full
space at order 4, a 2D grid at order 16. With fused multiply-adds they stay within $2.2
\times 10^{-6}$ of an array's peak, as without $Q$ ($2.6 \times 10^{-6}$). The plan's bytes
on the device are what a run allocates there.

*On two cards* (2026-12-11: the GTX 1080s of gauss and noether, driver 550.163, NVRTC 12.4
and NVIDIA's OpenCL 3.0; one binary, built in gauss's dev container, on both hosts). The
library's card tests pass on both through CUDA and through OpenCL: the step in the three
cases with and without $Q$, bit for bit, and without $Q$ the gradient, the Born run, the
Hessian's products and the Hessian between nodes as before. With fused multiply-adds a card
stays within $2.6 \times 10^{-6}$ of an array's peak with $Q$ ($4.2 \times 10^{-6}$
without). From the command line, a small attenuating run (`examples/explosion.toml` with
$Q_p = 80$, $Q_s = 40$: 21 files) is the same bytes on four cloud cores, on gauss's CPU, on
noether's (no AVX2, no FMA) and on both cards by both routes, and LOH.3's 8 files from both
cards by both routes are those four cloud cores wrote. Elastic runs are still the CPU's
there: `layered.toml` and LOH.1 on both cards by both routes, and the card runs of the
report's experiment `verification/gpu` (three forward runs and the tutorial's gradient, 17
arrays by two routes) give the committed hashes, which main's solver made.

LOH.3 against LOH.1 on the same grid of 6.8 M nodes, in Mcells/s:

| | LOH.1, elastic | LOH.3, three mechanisms | time for a cell update |
|---|---|---|---|
| gauss's card, CUDA | 664 | 409 | 1.62 times |
| gauss's card, OpenCL | 651 | 394 | 1.65 |
| noether's card, CUDA | 682 | 413 | 1.65 |
| noether's card, OpenCL | 670 | 400 | 1.68 |

So on a card attenuation costs 1.6–1.7 times the elastic run's time, less than the CPU's
2.0 (why wasn't looked for), and LOH.3's 10 s take 61 s there against 409 s on four cloud
cores. `layered.toml` steps at 456–475 Mcells/s, as it did before the change. During LOH.3
`nvidia-smi` showed 1334 MiB on the card: the plan's 1.24 GiB and the context. NVIDIA's
assembler gives `relax` 40 registers a thread, with three mechanisms or with five, as
`velocity` has (`stress` 36), so its blocks launch like theirs.

*LOH.3* [@day2003; @petersson2012] (`examples/loh3.toml`): LOH.1 with $Q_p = 120$, $Q_s =
40$ in the layer and 155.9, 69.3 in the half-space, the speeds given at 2.5 Hz, three
mechanisms over 0.15–15 Hz as SW4 runs it. Two references at the station 10 km out, both for
an exactly constant $Q$: the organisers' file (SW4's `tools/LOH.3_prose_corrected`, fetched
by `examples/loh3/fetch.sh`), and Axitra [@cotton1997], the discrete-wavenumber code that
gave LOH.1 its second reference, with Kjartansson's constant-$Q$ speeds [@kjartansson1979]
taken from the test's 2.5 Hz to the 1 Hz Axitra gives them at. Misfits over 9 s in %,
radial, transverse and vertical (L2; envelope and phase after [@kristekova2006]):

| | L2 | envelope | phase |
|---|---|---|---|
| the organisers' file against Axitra | 3.80, 4.14, 4.12 | 4.03, 4.35, 4.27 | 0.39, 0.28, 0.31 |
| 50 m, three mechanisms, against the file | 11.16, 8.85, 8.50 | 5.28, 5.42, 5.39 | 1.87, 1.63, 1.46 |
| 50 m, three mechanisms, against Axitra | 8.85, 6.56, 6.28 | 2.45, 1.58, 1.83 | 1.55, 1.40, 1.22 |
| 50 m, five mechanisms, against Axitra | 8.00, 5.72, 5.67 | 2.09, 1.15, 1.60 | 1.44, 1.18, 1.00 |
| 33 m, three mechanisms, against the file | 8.41, 7.30, 6.99 | 4.91, 5.36, 5.27 | 1.38, 1.24, 1.16 |
| 33 m, three mechanisms, against Axitra | 5.93, 4.74, 4.44 | 1.70, 1.43, 1.46 | 1.06, 1.01, 0.92 |

The two references differ by 4% in amplitude and almost nothing in phase: the organisers'
file is 0.96–0.98 of Axitra's, where LOH.1's was 1.2–1.9% small (the entry of 2026-12-08,
"LOH.1 against a second reference"). Which is right isn't settled here; the
solver's envelope misfit sides with Axitra, and against the file it stays near 5% on both
grids. The
phase misfit is LOH.1's at this spacing (1.1–1.5%), so it is the grid's. Five mechanisms
instead of three take 0.6–0.9 off the L2 misfit and 0.2–0.4 off the envelope's: that much is
the three-mechanism medium's 5% in $Q$, the rest the grid's. From 50 m to 33 m the L2 misfit
against Axitra falls to 0.67–0.72 of itself, the ratio of the spacings: first order, as
LOH.1's against the same code, where the free surface is the likely cause. With $Q$ the 50 m
grid's L2 misfit is below LOH.1's against Axitra (11.4, 9.3 and 8.7%): the waves trapped in
the layer, where the grid errs most, are the ones attenuation takes most of.

*In the report* (2026-12-12; its section "A medium that attenuates",
`report/sections/attenuation.tex`, and the experiments `attenuation/*`). The maintainer
asked for attenuation in the report, so the checks above became experiments with committed
data, and four of them measure more than the entry above has.

LOH.3 on five grids (`attenuation/loh3`, `loh3-fine`, `loh3-axitra`), three mechanisms
unless said, against Axitra at the station 10 km out, in %, radial, transverse and vertical:

| spacing | nodes | L2 | envelope | phase |
|---|---|---|---|---|
| 100 m | 0.87 M | 21.43, 13.72, 13.31 | 6.42, 2.66, 3.37 | 3.56, 2.90, 2.43 |
| 66.7 m | 2.90 M | 12.50, 8.73, 8.42 | 3.50, 1.84, 2.28 | 2.14, 1.86, 1.57 |
| 50 m | 6.84 M | 8.85, 6.56, 6.28 | 2.45, 1.58, 1.83 | 1.55, 1.40, 1.22 |
| 50 m, five mechanisms | 6.84 M | 8.00, 5.72, 5.67 | 2.09, 1.15, 1.60 | 1.44, 1.18, 1.00 |
| 33.3 m | 22.9 M | 5.93, 4.74, 4.44 | 1.70, 1.43, 1.46 | 1.06, 1.01, 0.92 |
| 25 m | 54.2 M | 4.73, 3.95, 3.64 | 1.45, 1.38, 1.31 | 0.85, 0.84, 0.80 |

The L2 misfit falls as the spacing to the powers 1.09, 0.90 and 0.94, fitted over the five
grids: first order down to 25 m, as LOH.1's against the same code. The envelope misfit
doesn't follow: below 50 m it stalls at 1.3–1.5%, and five mechanisms on the 50 m grid
already have 1.15% for the transverse part, which points at the three-mechanism medium's
5% in $Q$ rather than at the grid. The organisers' file is 3.80, 4.14 and 4.12% (L2) from
Axitra's and 0.967, 0.962 and 0.962 of it in amplitude by a least-squares fit. The 33.3 and
25 m runs took 1075 s and 3268 s on gauss's twelve threads (4.20 and 9.72 GiB), the others
26 s, 125 s, 355 s and 476 s on four cloud cores.

With the test's own source (`attenuation/loh3-narrow`: a spread of 0.05 s, where the example
has LOH.1's 0.06 s) and against the organisers' file, as the published numbers are: on a
100 m grid the envelope misfits are 9.9, 5.9 and 6.4% (mean 7.4) and the phase misfits 4.6,
3.4 and 3.2% (mean 3.7); on 50 m the means are 5.4 and 1.9%, the envelope's mostly the 4%
between the two references. The four codes of [@kristekova2006] have 16–32% and 9–24% on
this test, three of them on 100 m grids; their band and filters couldn't be checked, as for
LOH.1.

The cost on one machine (`attenuation/cards`: gauss's twelve threads and its GTX 1080,
LOH.1 and LOH.3 on the same 6.8 M nodes, in Mcells/s while stepping):

| | LOH.1, elastic | LOH.3, three mechanisms | time for a cell update |
|---|---|---|---|
| CPU | 166 | 99 | 1.68 times |
| card, CUDA | 675 | 410 | 1.65 |
| card, OpenCL | 662 | 395 | 1.68 |

So the CPU's 2.0 times above ($120^3$ nodes on four cloud cores) isn't general: on gauss
the CPU pays what the card pays. The memory is 2.01 times the elastic run's on the CPU and
1.95 on the card, and LOH.3 takes 3415 steps where LOH.1 takes 3391, since its time step
follows the unrelaxed speeds. Every file of the three GPU runs by both routes is the CPU's
but `run.json` (22 comparisons of 11 arrays, an attenuating explosion among them).

Plane waves by frequency (`attenuation/plane-waves`: $Q_p = 60$, $Q_s = 30$ at 10 Hz, three
mechanisms over 0.5–50 Hz, two records 400 m apart): from 3 to 26 Hz the $Q$ read off the
records' spectra is within 0.68% (P) and 0.37% (S) of the stepped mechanisms' and the phase
speed within 0.008% and 0.004%. Outside that band the ratio of the spectra is the window's
leakage and round-off (1 Hz read 72 and 26 for the mechanisms' 62 and 30), so the
experiment keeps 3–26 Hz and says so. The mechanisms themselves hold $Q_p$ within 6.7% and
$Q_s$ within 5.0% of constant over their band: $Q_p$ mixes two moduli's ripples, each 4.8%.

The full space (`attenuation/full-space`) is the physics tests' survey with its traces
kept: 0.0043–0.0069% (explosion) and 0.0017–0.0076% (force), 0.016–0.032% and
0.0073–0.023% with the moduli at the traces' own frequencies, and the elastic solutions
4.8–10.3% and 7.9–19.1% away. At the highest frequency the wavelet holds, 37.5 Hz, the
moduli are met 1.06% above the trace's frequency.

The report's other experiments read current through one more checked change
(`report/checked-changes.toml`): `Cargo.toml` gained the study's test target, and the eleven
quick solver experiments, rerun, gave the committed files. `src` didn't change for the
report.

**Decision.** Attenuation is in the forward solver, on the CPU and on the GPU's kernels, opt-in
by giving a model `qp` or `qs`; three mechanisms are the default. Next: the adjoint with
memory and gradients with $Q$ known, from checkpoints only, since a medium that attenuates
can't be stepped back (the memory would grow as $e^{\omega_l t}$).

**Reproduce:** `cargo test --release --lib attenuation`, `cargo test --release --lib
attenuat`, `cargo test --release --test physics attenuat` (the closed forms; the misfits are
printed with `--nocapture`); for the OpenCL build, PoCL as AGENTS.md says. LOH.3:
`examples/loh3/fetch.sh`, `examples/loh1/axitra.sh` (needs gfortran), `just run
examples/loh3.toml` (409 s and 1.31 GiB on four cloud cores), `python3
examples/loh3/compare.py out/loh3`; five mechanisms take `mechanisms = 5` in its
`[attenuation]` (1.61 GiB), and the 33 m grid `points = [361, 421, 151]` with `spacing =
33.333333333333336` (4.20 GiB; 47 minutes on four cores that the test suite shared). On a
machine with a card, from its host with both built in the dev container: the library's test
binary with `VIBE_RATIONS_CUDA_REQUIRED=1 VIBE_RATIONS_OPENCL_REQUIRED=1` and the filters
`a_gpu_ an_opencl_device_ nvrtc_compiles --test-threads 1 --nocapture`; `vibe-rations run
examples/loh3.toml --gpu=cuda` and `--gpu=opencl` beside the CPU's run, every file but
`run.json` compared; the registers from `nvcc -arch=sm_61 --fmad=false -DSTENCIL_L=4
-DMECHANISMS=3 -Xptxas -v -c src/cuda/kernels.cu`. The 1D prototype and the design are the
project's, not the repository's. The report's experiments: `python3 report/report.py run
attenuation/full-space attenuation/plane-waves attenuation/loh3 attenuation/loh3-narrow`
(25 minutes on four cores), `attenuation/loh3-fine` (73 minutes on gauss's twelve threads,
9.7 GiB), then `attenuation/loh3-axitra` (seconds; it reads the others' committed traces),
and on the host of a machine with a card `PATH=$PWD/target/release:$PATH python3
report/report.py run attenuation/cards --no-build` (10 minutes).

## 2026-12-10 — How often a running run's status is saved

**Question.** After a restart, `vibe-rations serve` marks a run that was running interrupted
at the step its `status.json` last had, which was where it was started or resumed, or where
the sweep found it after a request (once a minute with the default times): restarted within
a minute of its start, a run that had reached steps 433–716, its snapshots written that far,
read step 0. Saving at every chunk's end would be ten writes a second while the run is
watched. How large is the file, what does a save cost, and how often should a running run's
be written?

**Method.** (1) The size of `status.json` for runs set up paused (so that its `info`, with
each receiver's position, is filled in) from `examples/explosion.toml` (71 receivers),
`examples/layered.toml` (97) and `examples/layered-2d.toml` (209), and from the explosion
with its receiver line's `count` raised to 2001, on a release build of `serve`. (2) The time
of each save (`serde_json::to_string_pretty`, then `fs::write`), printed by a build with a
timer around `Run::save`, for the explosion and its 2001-receiver form run for 16 s each,
headless (2 s chunks), saving every 5 s. Four idle cores of a cloud container, the data
directory on ext4.

**Results.**

| run | receivers | `status.json` | a save | a day at one save each 5 s |
|---|---|---|---|---|
| explosion | 71 | 6.7 kB | 0.6–1.2 ms | 116 MB |
| layered | 97 | 8.5 kB | | 147 MB |
| layered-2d | 209 | 14.5 kB | | 250 MB |
| explosion, longer line | 2001 | 130 kB | 0.9–1.2 ms | 2.2 GB |

The file grows by about 60 bytes a receiver. Each save holds the run's status lock, which
status requests take, for about a millisecond. With 2 s chunks and saves due every 5 s, a
save came every third chunk, at steps 470 and 1235 of the explosion (6 s apart).

**Decision.** Save a running run's status at the end of a chunk once its step has moved and
5 s have passed since the save before (`server::SAVE_EVERY`). A run interrupted can't go on
(there are no checkpoints yet), so its step only says how far it got; 5 s and a chunk behind
its snapshots says that well enough, and a shorter time would buy seconds of it for more
writes. `tests/remote.rs`'s `a_running_run_is_found_near_where_it_got_to_after_a_restart`
kills a server (SIGKILL) more than 5 s after a running run reached a step and finds the run
at that step or later after a restart (it found step 0 before, against 29 seen).

**Reproduce.** Sizes: `vibe-rations serve --data D`, `POST /api/runs?name=N` with each
configuration, `POST /api/runs/ID/start?paused=true`, then the size of `D/ID/status.json`.
Times: put a timer and an `eprintln!` around `Run::save`'s serialising and writing, run a
configuration with `duration` raised to 20 s, started, for 16 s, and read the server's log.

## 2026-12-10 — A 2D run's speed as a machine's

**Question.** A run server lists its finished runs' speeds (`GET /api/info`), and the Plan
tab times runs on its machine by them, as it times them by a speed imported from a run's
`run.json`. The page's first examples are 2D. Does a 2D run's speed say how fast the same
machine runs 3D ones?

**Method.** `examples/explosion-2d.toml` (101 × 1 × 67 nodes) and `examples/explosion.toml`
(101 × 101 × 67), three runs each, alternating, with a release build of `vibe-rations run`
on a cloud container's four idle cores (four threads, AVX2 loops); the speed each `run.json`
records (`mcells_per_second`, its stepping only). A review of the page measured the same on
a run server and on another machine.

**Results.**

| run | grid | Mcell/s | stepping |
|---|---|---|---|
| explosion-2d | 101 × 1 × 67 | 12.3, 12.9, 14.0 | 0.45–0.51 s |
| explosion | 101 × 101 × 67 | 67.9, 70.4, 74.7 | 4.88–5.38 s |

The 2D run steps five to six times slower a cell, its rows too short to keep the threads
busy. A profile at 12.3–14.0 Mcell/s times explosion.toml's 365 M cell updates at 26–30 s
against the 4.9–5.4 s it steps in. The review saw the same: after explosion-2d ran on a run
server (13.2 Mcell/s), the Plan tab timed explosion.toml there at "about 28 s", which
stepped in 5.16 s (70.7 Mcell/s); elsewhere 7.64 against 36.9 Mcell/s, "about 48 s" against
9.9 s, and an imported 2D `run.json` (11.9) "about 31 s" against 7.0 s (51.8).

**Decision.** A machine's speed is its 3D runs' (`Timed::is_3d` in `web/src/settings.rs`),
as a built-in profile's is and as the browser's own already was (app.js keeps only 3D
runs'): a run server's 2D runs time nothing, and a 2D run's file is refused at import,
saying why. A 2D plan is timed by 3D speeds as `estimate_time` caps them (`SPEED_2D`). The
server keeps its 2D runs' speeds apart from its 3D runs' (`machine::KEPT` of each), so that
the page's 2D examples can't push the 3D ones out. Not changed here: `SPEED_2D`'s 30–70
Mcell/s were measured on 101 × 101 and 201 × 201 nodes, and explosion-2d's 6.8 k nodes ran
at 12–14, so the stepping of a 2D plan that small is timed 0.2–0.4 s short.

**Reproduce.** `vibe-rations run examples/explosion-2d.toml --out e2d` and `vibe-rations run
examples/explosion.toml --out e3d`, three times each, then `mcells_per_second` and
`wall_seconds` in each `run.json`.

## 2026-12-10 — An inversion's speed and its runs' set-up

**Question.** `inversion.json` records its runs' speed (`mcells_per_second`), and the Plan
tab times an inversion on a run server by the speeds of the inversions it finished. The
inversion times its runs whole, each one's set-up with its stepping, while `run.json` and
`gradient.json` leave set-up out, and `estimate_time` adds each run's set-up besides (0.2 s
and 0.18 µs a node, `SET_UP`). Does a profile at an inversion's recorded speed time the same
inversion as it went?

**Method.** The review's sphere inversion: `examples/sphere-inversion.toml` with `dt =
1.2e-3`, `pml_vp_max = 2800.0`, Taylor coefficients and no snapshots (36 × 32 × 26 nodes, 2
shots, 5 iterations, rebuilt), its observed traces from the same with a sphere of 2700 m/s
at (175, 155, 140) m, radius 40 m. `vibe-rations invert`, timed from outside, on a cloud
container's four idle cores; then `estimate_time` (through a small program over the web
crate) for its plan (`vibe-rations plan --json`) on a CPU profile at the speed its
`inversion.json` recorded, before and after the change below.

**Results.** The inversion took 14.92 s, of which `inversion.json` recorded 14.88 s over
76.12 forward runs: 38.3 Mcell/s. The planner counts 72.64–79.6 forward runs, whose middle is
76.12, and set 22 runs up. With set-up added it said 18.72–20.08 s, the inversion 25% under
its low end; the middle, 19.40 s, is 14.88 s and 22 × 0.2054 s. Without it, 14.20–15.56 s,
whose middle is 14.88 s. The review measured the same (15.14 s against 18.93–20.31 s), and
under load (23.29 s against 26.74–28.87 s).

**Decision.** A profile whose speed was measured on inversions (`Profile::set_up_in_speed`:
a run server's inversions, an imported `inversion.json`) times an inversion with no set-up
added, its notes saying so. Not the other way, an inversion timing only its runs' stepping:
`SET_UP` for an inversion's runs, which read and write no files, also stands for their
stepping slower on a grid as small as the sphere's than the built-in profiles' larger grids
do, and a speed measured on the inversion has that in it already. A run's and a gradient's
speed still leave set-up out, which the planner adds. A test in `web/src/settings.rs` holds
the middle of the range to the time recorded
(`an_inversions_speed_times_an_inversion_without_its_set_up_again`).

**Reproduce.** `vibe-rations run --shots truth.toml --out observed`, then `time vibe-rations
invert start.toml --out inv-out` and `vibe-rations plan --json start.toml > plan.json`; then
`settings::estimate_time` on that plan, `{"kind": "invert"}`, and a CPU profile at
`inv-out/inversion.json`'s `mcells_per_second` (with `set_up_in_speed` true, and without).

## 2026-12-10 — Gradients on a GPU rebuilt from the band

**Question.** A gradient on a GPU replays checkpoints, and the segment of velocities it keeps on
the card sets how large a model fits: whole Marmousi2 in 3D at 25 m (21.5 M padded nodes,
1,750 steps) needs 23.2 GiB there, 17.7 GiB of it 74 copies of the velocities, against a GTX
1080's 8. The CPU's inversions have rebuilt the forward wavefield backwards from the band
around the layers since 2026-11-24 (45% less memory, about 16% more time). Can a card rebuild
it too, with the CPU's rebuilt bits, and what does that leave on the card?

**Design** (`gradient --gpu --reconstruct`; `[inversion] reconstruct = true` with `invert
--gpu`, `--cpu` or `--worker`; `cuda::gradient_with`, `GpuSolver::step_back`).

- *A step back on the card* is `Solver::step_back_with`'s, in its order: the moment tensors
  withdrawn, the stress update with the kernels' sign $-1$ and the layers off, the band's
  stresses put back, the mirror; then the forces, the velocity update, the band's velocities,
  the mirror. The kernels already took a sign and a switch for the layers (for the adjoint),
  and multiplying by $\pm 1$ is exact. A source is withdrawn by `inject` adding its value's
  negative (`negate`, the spare four bytes of the kernels' arguments), as `Source::withdraw`
  does on the CPU.
- *The band.* Where each of a record's values is read from goes to the card once
  (`GpuSolver::band`); `gather` saves a record and a new kernel, `place`, puts one back. The
  records stay on the host with the checkpoints, one crossing each way a step (7.6 M values,
  29 MiB, for whole Marmousi2), so the card holds a single copy of the velocities, those after
  the step being taken back, where a replay holds a segment's.
- *Segments.* The same lengths as the CPU's (`reconstruction_segment` from the same sizes):
  the drift depends on where each segment starts from an exact checkpoint, so other lengths
  would give other bits.
- *Where it applies.* `[inversion] reconstruct` became optional: left out, an inversion alone
  on the CPU rebuilds and one on a card or spread over workers replays, as before; `true` or
  `false` holds for every worker, and the worker protocol (version 3) carries it. The
  Hessian's products and probes replay checkpoints whatever it says, since rebuilt products
  were $1.4 \times 10^{-5}$ asymmetric against $1.5 \times 10^{-6}$ replayed (2026-11-27).

**Results.** On the kernels run by the CPU (`cuda::Host`), the rebuilt gradient, the
illumination, the misfit, the traces and the state rebuilt before the first step are the
CPU's rebuilt ones bit for bit, for water over rock under a free surface, a full space at
order 4 and a 2D grid at order 16, in one segment, in segments of 7 steps and in those that
need least memory (`a_rebuilt_gradient_on_the_kernels_is_the_solvers_bit_for_bit`; a step
back that left the sources' sign alone failed it). So is an inversion on the kernels with
`reconstruct = true` against one alone on the CPU (two iterations, the gradients and models),
and one spread over a worker process against one alone, rebuilding or replaying (`tests/cli.rs`).
The memory plan counts what the card holds byte for byte (`Plan::gpu_reconstruct_bytes`,
`memory.gradient.gpu_reconstruct_device` in `plan --json`):

| Model | Gradient on a GPU, replayed | Rebuilt | Host, rebuilt (checkpoints + band) |
|---|---|---|---|
| Marmousi2 whole, 25 m | 23.2 GiB | 5.77 GiB | 6.0 + 6.2 GiB |

So whole Marmousi2's gradients and inversions fit one GTX 1080, which they didn't.

*On the cards* (gauss's and noether's GTX 1080s, 2026-12-13, at 05ade01). Both rebuild tests
pass through CUDA and OpenCL on both machines, bit for bit, every case on a device with the
CPU's arithmetic, and so do the ten other card tests. On Marmousi2's central part
(`central.toml` against `central-true.toml`'s traces, on gauss) the gradients rebuilt on
gauss's CPU, through CUDA and through OpenCL are the same files, and the replay's differ by
the drift, as on the CPU:

| Central part, gauss | Wall | Card, at its peak | Planned for the card |
|---|---|---|---|
| CPU, rebuilt | 115.2 s | – | – |
| CUDA, rebuilt | 33.8 s | 749 MiB | 610 MiB |
| OpenCL, rebuilt | 32.6 s | 749 MiB | 610 MiB |
| CUDA, replayed | 27.8 s | 2,483 MiB | 2,112 MiB |

So on the card the rebuild takes 1.22 times the replay's time for 0.30 times its memory,
and 3.4 times less time than the CPU's rebuild. The card holds 137 MiB over the plan
rebuilt and 371 MiB replayed: the driver's context and its rounding of allocations, which
the plan can't count. Whole Marmousi2 (`whole.toml`, nine explosions, 1,750 steps) rebuilt
through CUDA took 5 min 20 s, 5.9 times its forward run's 54.4 s, with 6,047 MiB on the card at
its peak (planned 5,910) and 16.0 GiB on the host. The replay plans 23.2 GiB; it ran its
forward pass for a minute, then the correlations found 4.73 GiB free where they needed
20.13. Since then a gradient checks before its forward run steps that the adjoint run's
fields and the correlations fit beside it, and a replay's refusal names the rebuild.

**Decision.** An option, not a default, on a card and on workers (the maintainer, 2026-12-10:
the Hessian is the main goal, the rebuild a feature): replay stays exact and the default
there, and the Hessian's runs stay on it. Where a replay doesn't fit a card, as whole
Marmousi2's doesn't, the rebuild does, at about a fifth more time than a replay would take.

**Reproduce.** `cargo test --release --lib cuda::tests::a_rebuilt_gradient` (no card needed);
on a card `VIBE_RATIONS_CUDA_REQUIRED=1 VIBE_RATIONS_OPENCL_REQUIRED=1` with
`a_gpu_rebuilds_the_solvers_gradient_bit_for_bit` and
`an_opencl_device_rebuilds_the_solvers_gradient_bit_for_bit`, run on the host from the lib's
test binary (`cargo test --release --lib --no-run`). After `just marmousi2`: `vibe-rations run
examples/marmousi2/central-true.toml --gpu=cuda --out out/rebuild/central-true`, then
`vibe-rations gradient examples/marmousi2/central.toml --observed out/rebuild/central-true`
with `--reconstruct`, `--gpu=cuda --reconstruct`, `--gpu=opencl --reconstruct` and
`--gpu=cuda`; the same with `whole-true.toml` and `whole.toml`. The card's memory came from
`nvidia-smi --query-gpu=memory.used -lms 200`; `vibe-rations plan <config> --json` gives
`memory.gradient.gpu_device` and `gpu_reconstruct_device`.

## 2026-12-10 — Splitting a run into slabs

**Question.** Can one run be split over several GPUs or machines, each holding a part of the
grid, and give the same results? The scope written the same day proposed slabs along $x$, each
a solver of its own, with the halos across the cuts swapped between the half steps. Before any
network or GPU code: does such a split, in one process on the CPU, leave every number of a
forward run unchanged, and what must a slab carry for that?

**Method.** `src/slabs.rs` and `run --slabs N`. Each slab is a solver over its nodes along $x$
alone (`Solver::slab`), padded by the whole grid's halo, $L$ nodes, with its window of the model
(`Model::window`) and the material made from that window and the next slab's first plane
(`Material::of_first`). The layers along $x$ go to the outer slabs; along $y$ and $z$, and the
sponge, every slab has the whole's at its nodes. The slabs step as rayon tasks; after the
velocities' half step $v_x$, $v_y$ and $v_z$ are swapped across each cut, $L$ planes each way,
and after the stresses' half $\sigma_{xx}$, $\sigma_{xy}$ and $\sigma_{xz}$: the fields each
update differentiates along $x$. Receivers read with the whole grid's interpolation weights
(`Sampling`, the point-weight functions moved out of the solver), each term from the slab that
holds its value, summed in the same order (`PointOp::weigh`). Sources must lie $L$ nodes from a
cut, where a slab's weights are the whole's; even cuts move as little as keeps them clear.
Unit tests compare every slab with the undivided run after every step, all nine fields at its
nodes, the stresses' halos and the layers' memory, and the traces at the end, bit for bit: a 3D
grid of 48 × 20 × 22 with a free surface and its sponge, layers elsewhere, a model with its own
$v_p$, $v_s$, $\rho$ at every node and a tenth of the nodes fluid, an explosion and a force on the
surface in different slabs, receivers of $v_x$, $v_y$, $v_z$ and $p$ on two lines across every
cut, on the nodes and between them; cut at nodes 20 and 26, at 6, 10, 38 and 42 (outer slabs
the layers alone, one slab as wide as the halo), and not at all; and a 2D grid of 60 × 22 at
order 12 (a halo of 6) with `surface_slope`, cut at 22, 40 and 46. Then `run --slabs` against
`run` on four examples, file by file.

**Results.** Every slab's state is the undivided run's after every step, and every trace,
gather, time and receiver file is the same byte for byte:

| Example | Grid | Slabs (cuts at nodes) | Files the same |
|---|---|---|---|
| `explosion-2d` | 101 × 67 | 2 (46), 3 (33, 67) | all |
| `explosion` | 101 × 101 × 67 | 2 (46), 4 (25, 46, 75) | all |
| `layered-2d` | 241 × 81 | 2 (116), 5 (48, 96, 144, 192) | all |
| `layered` | 129 × 129 × 81 | 3 (43, 86) | all |
| `loh3`, 2 s | 241 × 281 × 101 | 3 (80, 160) | all |

`run.json` differs only in `slabs`, in `snapshots` (none written yet) and a warning saying so.
Three deliberate mistakes each fail the tests at the first or second step: the material made
without the next slab's plane, $\sigma_{xz}$'s swap replaced by $\sigma_{yz}$'s, and one halo
plane fewer swapped. What a slab must carry:

1. The next slab's first plane of the model, once, for the material's means at its last
   plane ($\rho$'s arithmetic, $\mu$'s harmonic).
2. All $L$ halo planes on the side a field's stencil reaches furthest: per field $2L - 1$
   planes in all, $L$ one way and $L - 1$ the other. The prototype swaps $L$ each way, one
   plane more than needed per field: 96 bytes per cut node each way a step at order 8,
   against 84.
3. The order inside a step: the sponge damps all nine fields at the end of the stresses' half,
   velocities included, so the velocities' halo, swapped before it, is stale until the next
   swap. Only the stress update reads it, after that swap, so nothing reads a stale value; a
   split over machines must keep the swaps where they are.
4. Interpolation shortens near an end of the grid, so a slab's own weights near a cut are not
   the whole's. Receivers there read with the whole's weights, term by term; sources stay
   $L$ nodes away. Every example has a receiver on every node along $x$, so receivers across
   the cuts were needed from the start.
5. Attenuation (merged into `main` on 12 Dec, after this entry was first written) adds
   nothing to swap: each node's relaxation mechanisms are stepped from its own strain rates,
   so their memory stays in its slab, and the shear moduli's relaxation between nodes takes
   the next slab's first plane through the same `Material::of_first`. A unit test with $Q$
   different at every node (the fluid nodes' bulk modulus losing alone) and every mechanism's
   memory compared after every step, and LOH.3 cut 2 s long into three, are the undivided
   runs' bit for bit.

In one process the split is slower. On `layered.toml` without snapshots and 1 s long, the
undivided run took 13.4 s on four threads and three slabs 19.1 s; on one thread 50.2 and
70.1 s. The swaps took 1.25 s of the 19.1, the receivers 0.02 s. The rest is most likely the
rows: $x$ is the fastest axis, so a slab's rows are a third as long (43 nodes, not 129), each
with 8 halo values, and the per-row work and the padding are paid three times as often. Not
traced further. LOH.3's three slabs, rows of 80 nodes, took 147 s against 123 s (20% more,
four threads, with its attenuation).

**Decision.** The split is exact, so the next phases can build on it: gradients and the
Hessian's products on slabs (the adjoint is the same step, so the same swaps), snapshots
gathered from the slabs with the whole grid's weights, sources across a cut (the receivers'
treatment, transposed), the swaps over a network or between GPUs (pack the planes, send, unpack:
96 bytes per cut node each way a step), and the memory plan of a split run. In 3D a cut along
$y$ would keep the rows whole; a 2D section can only be cut along $x$ or $z$. `run --slabs` is a
prototype; nothing else changes.

**Reproduce.** `cargo test --release --lib slabs` and `cargo test --release --test cli
run_in_slabs`; then `vibe-rations run examples/layered.toml --out a` and
`vibe-rations run examples/layered.toml --slabs 3 --out b`, and `cmp` each file but the
snapshots. The timings: the same with `layered.toml`'s snapshots removed and `duration = 1.0`,
`--threads 4` and `--threads 1`. LOH.3: `examples/loh3.toml` with `duration = 2.0`, whole
and `--slabs 3`.

## 2026-12-11 — Transmission against reflection on the disk: VSP and crosswell

**Question.** On the disk of "What the Hessian adds" the Hessian's one clear message was the
coupling of $v_s$ and $\rho$: 0.59 from every side, 0.83 from the top, where it drove $\rho$'s
cross-talk. Is that coupling a property of the target or of the survey? Put the same disk
between wells: what do a VSP and a crosswell survey recover, how do their Hessians couple the
parameters, and what error bars do they give, against the surface (top) and every-side surveys?

**Method** (`studies/hessian_study/transmission.rs`, `just transmission <case>`; a module of
`hessian_study`, so that the report's disk experiments stay current). The disk, background,
grid, sources, scores and inversion of the disk entry, and the posterior of "Error bars and
cross-talk from the Hessian" (prior smoothed over 80 m, $\sigma$ = 0.1, 384 products, read at
30–100% noise; target within 200 m of the centre). The wells are the every-side survey's side
lines, 550 m either side of the disk's centre. *VSP*: the top's 8 shots, receivers down the left
well (54, every 20 m). *Crosswell*: 8 shots down the left well, receivers down the right (54). So
both carry the top's amount of data (8 shots, 56 receivers); every side has 32 shots and 220
receivers. Per survey: L-BFGS for 200 iterations at 20% and 2%, Hessian blocks (Gauss–Newton and
full at the start, Gauss–Newton at the truth, 20%) at the four points of the disk entry, and the
posterior at the start and at L-BFGS's model (20%). The top's and every side's inversions and
posteriors are the report's (`hessian/disk-*`, `hessian/posterior-*`): the study gives them bit
for bit (the top's L-BFGS and start posterior checked on a two-shot run; its own blocks for both
match the report's `blocks.csv` to every printed digit). Commit d5a9333, run 10–11 Dec on gauss
and noether: the blocks on noether's GTX 1080 (6.5–6.7 min a survey, every side 69 min), the
rest on 3–5 CPU threads beside other jobs (L-BFGS 43–70 min, posteriors 2.1–3.1 h).

**Results.** *L-BFGS after 200 iterations* ($v_p$ error, $v_s$ error, $\rho$ cross-talk; misfit
left):

| Survey | 20% | 2% |
|---|---|---|
| top | 0.680, 0.715, 0.473; $1.5 \times 10^{-3}$ | 0.748, 0.669, 0.152; $5.2 \times 10^{-4}$ |
| VSP | 0.384, 0.230, 0.116; $3.8 \times 10^{-5}$ | 0.577, 0.271, 0.041; $1.8 \times 10^{-5}$ |
| crosswell | 0.349, 0.244, 0.122; $1.2 \times 10^{-5}$ | 0.496, 0.280, 0.030; $5.4 \times 10^{-6}$ |
| every side | 0.233, 0.150, 0.050; $2.4 \times 10^{-6}$ | 0.245, 0.179, 0.035; $4.9 \times 10^{-7}$ |

With the top's amount of data, both well surveys halve its $v_p$ error, take two thirds off its
$v_s$ error and a factor of four off its $\rho$ cross-talk at 20%; at 2% the crosswell's
cross-talk is the smallest of all four (0.030). After iteration 100 the well surveys' $v_s$
errors move by only 0.01–0.04 more, their $v_p$ errors by 0.06–0.18 (crosswell at 20%: 0.45 to
0.35). The crosswell's cross-talk at 20% grows late, from 0.084 at iteration 50 to 0.122 at 200,
as $v_p$ improves.

*The Hessian's blocks* (Gauss–Newton at the disk's centre; correlations and $\rho$'s diagonal
over $v_s$'s):

| Survey | start: $v_s\rho$, $v_p\rho$, $\rho : v_s$ | truth: $v_s\rho$, $v_p\rho$, $\rho : v_s$ |
|---|---|---|
| top | 0.84, 0.23, 1.06 | 0.80, 0.16, 0.59 |
| VSP | 0.58, 0.08, 0.39 | 0.63, 0.10, 0.22 |
| crosswell | 0.09, −0.005, 0.14 | 0.14, 0.07, 0.09 |
| every side | 0.59, 0.12, 0.42 | 0.61, 0.11, 0.22 |

The crosswell all but decouples $v_s$ from $\rho$: 0.09–0.24 at the start over the four points
(the largest 250 m right of the centre, nearer the receivers' well), against 0.52–0.72 from the
VSP. It also sees $\rho$ least: its diagonal is a tenth of $v_s$'s. That is what transmission
should give: a change of density with the speeds held scatters little forwards, and what it
scatters at wide angles the wells don't record. The VSP, which records the disk's scattering
sideways, couples like every side. In the Gauss–Newton blocks $v_p$–$v_s$ stays small
everywhere (−0.17 to +0.02). The full
Hessian at the start is indefinite at the disk for both well surveys: the crosswell's $v_s$ and
$\rho$ diagonals are negative at all four points (−0.25 to −0.61 and −0.08 to −0.27, against
Gauss–Newton's +0.15 and +0.02–0.04), the VSP's near zero or negative at the centre and right
edge. Along the posterior's leading eigenvectors the full curvature at the start is 290 against
Gauss–Newton's 1520 (crosswell, rank 1), −59 against 237 at rank 3; at L-BFGS's model they agree
to three digits. Transmitted waves overlap the residual in time all the way across, so the
second-order part is large until the model fits, as it was from every side at 20%.

*The posterior* (at 30% noise; standard deviation over the prior's at the target, same-node
correlations; at L-BFGS's model also the disk's error in standard deviations, rms over the
target):

| Survey | start: std $v_p$, $v_s$, $\rho$; corr $v_p\rho$, $v_s\rho$ | L-BFGS's model: std; error in std $v_p$, $v_s$, $\rho$ |
|---|---|---|
| top | 0.47, 0.44, 0.45; −0.60, −0.42 | 0.050, 0.031, 0.100; 15.6, 29.2, 5.9 |
| VSP | 0.42, 0.094, 0.57; 0.00, −0.14 | 0.21, 0.079, 0.49; 1.9, 3.4, 0.24 |
| crosswell | 0.30, 0.030, 0.37; 0.00, −0.20 | 0.16, 0.032, 0.33; 2.2, 7.5, 0.36 |
| every side | 0.020, 0.011, 0.060; 0.01, 0.16 | 0.022, 0.010, 0.059; 10.1, 15.2, 0.84 |

- At the start the well surveys pin $v_s$ (the crosswell's error bar 15 times narrower than the
  top's) and leave $\rho$ the widest of the three, while the top's three are equal and traded
  against each other. At 100% noise: VSP 0.55, 0.22, 0.79; crosswell 0.38, 0.074, 0.61.
- Unlike the top's, the well surveys' $v_s$ and $\rho$ error bars change little between the
  start and L-BFGS's model ($v_s$ 0.030 and 0.032 for the crosswell, against the top's 0.44 and
  0.031), and $v_p$'s halves: the waves that cross the target don't depend on the disk sending
  them back.
- The disk's remaining error in standard deviations is far smaller from the wells (at 100%:
  VSP 1.0, 1.4, 0.15; crosswell 1.3, 3.1, 0.20; top 6.6, 12.0, 2.2), but mostly because their
  bars are wider; the disk's sharp edge still lies outside the 80 m prior, so this tests the
  bars no better than before.
- The predicted recovery $R a$ at 30% ranks the surveys as L-BFGS does: $v_p$ error 0.40
  (every side), 0.54 (crosswell), 0.61 (VSP), 0.70 (top); $\rho$ cross-talk 0.074, 0.20, 0.13,
  0.61 against L-BFGS's 0.050, 0.122, 0.116, 0.473.

**Decision.** The $v_s$–$\rho$ coupling that the disk's Hessian stated is the survey's, not the
target's: reflected and sideways-scattered waves tie the two (0.58–0.84), transmission doesn't
(0.09–0.14). So what the Hessian says about cross-talk depends on the geometry, and it says it
before any inversion is run, in the blocks and in the posterior's correlations. At 2%, where the
problem is nearly linear, the crosswell leaves the least $\rho$ cross-talk of the four surveys.
At 20% its cross-talk grows late, as $v_p$ improves, to the VSP's, which the Gauss–Newton
coupling doesn't predict; its full Hessian is indefinite at the start. With the same amount of
data, transmission recovers this disk's $v_p$ 1.3–2 times and its $v_s$ 2.4–3.1 times better
than the surface survey, and density is what it sees least. Not tried: wells with a free surface
on top, and a target off the line between the wells.

**Reproduce:** `just transmission <case>` for `{vsp,crosswell}_{20_lbfgs,2_lbfgs,psf,start,final}`
and `{top,edges}_psf` (`POSTERIOR_DEVICE=cuda` steps them on a GPU; the blocks take minutes
there, the rest hours on CPUs); `DISK_QUICK=1` runs any of them in a minute with two shots a
line. Cases `top_*` and `edges_*` other than the blocks repeat the report's
`hessian/disk-*` and `hessian/posterior-*`.

## 2026-12-11 — Marmousi2: long offsets over the whole section

**Question.** Every Marmousi2 inversion so far recorded offsets of up to 4.5 km for 3.5 s, and
from the start smoothed over 250 m the central part's $v_s$ update pointed away from the truth
below 750 m. Diving waves at long offsets carry the long wavelengths a smooth start lacks
[@virieux2009]. Does a survey that records to 16 km for 7 s change that? Or, as checks before
the runs suggested, does the 250 m start already hold those long wavelengths, so that long
offsets matter only from a cruder start?

**Method** (`examples/marmousi2/long-offset{-true,,-near,-far,-1km-near,-1km-far-first}.toml`,
`studies/marmousi2_study.rs` `long_offset_by_region`). The whole 17 km section at 25 m (681 ×
41 × 141 nodes, 2.5D as `whole.toml`), nine explosions every 2 km at 50 m, 641 receivers every
25 m from 0.5 to 16.5 km on the seafloor's first solid nodes (475 m), $v_x$ and $v_z$, 7 s at
2 ms. Twenty L-BFGS iterations of plain L2 for $v_p$ and $v_s$, the top 500 m fixed, density
the truth's, checkpoints replayed (`reconstruct = false`). Variants differ only in the mute or
the start:

- *all* (`long-offset`): every offset, from the 250 m start;
- *near*: the first 4.5 km, the 6 km parts' longest offset (a mute after the line
  $t = (|x| - 4500)/50$ m/s, so whole traces by offset, tapered over 350 m);
- *far*: only what lies beyond about 4.9 km (the same line, kept before it);
- *1 km near*: the first 4.5 km from a start smoothed over 1 km (`25m-smooth1000`, `extrude
  --smooth 1000`; not in `convert.sh`, which two report experiments depend on);
- *1 km far first*: from that start, ten iterations far only, then ten with every offset.

Checks made before the runs (cloud, 9 Dec): ray paths on the true section turn at 475–650 m up
to 4 km offset, at about 2.2 km from 6 km and at 3 km at 16 km, so no wave in a 3.5 s record
turns below about 1.5 km; offsets beyond 5 km hold about 1% of the balanced L2 misfit and the
250 m start predicts their first arrivals within 0.01–0.09 s, where the 1 km start lags
0.17–0.43 s. The truth was made on noether's GTX 1080 (`run --shots --gpu`, 5 min); every
inversion ran from gauss's GTX 1080 with noether's GTX 1080 as `--worker` (7877 of 8192 MiB on
each card; a gradient 148–154 s a shot on either; about 15 min an iteration, 5.3 h a run).
noether can't drive `invert --gpu` itself: its host check takes the CPU plan's 16.4 GiB peak
against noether's 15.6 GiB, where the GPU path holds about 9 GiB (a fix for `src/main.rs`).
Scored by depth band against each variant's own start, over the whole section and its
western (0–6 km), central (6–12 km) and eastern (12–17 km) parts, after 5, 10, 15 and 20
iterations.

**Results.** Misfit left after 20 iterations (each of its own misfit): all 62.9%, near 61.4%,
far 66.9%, 1 km near 80.4%. 1 km far first: 87.9% of the far misfit after its ten far iterations,
then 92.8% of every offset's misfit after the ten with every offset (5.375 to 4.987).

Error ratio and cosine over the whole section after 20 iterations:

| variant | | 500–750 m | 750–1000 | 1000–1500 | 1500–2500 | 2500–3125 |
|---|---|---|---|---|---|---|
| all | $v_p$ | 0.919 +0.40 | 1.001 +0.13 | 1.021 −0.09 | 1.014 −0.19 | 1.011 −0.20 |
| | $v_s$ | 1.036 +0.11 | 1.114 −0.19 | 1.147 −0.24 | 1.133 −0.45 | 1.089 −0.33 |
| near | $v_p$ | 0.921 +0.40 | 1.004 +0.13 | 1.023 −0.09 | 1.015 −0.19 | 1.012 −0.20 |
| | $v_s$ | 1.038 +0.11 | 1.121 −0.19 | 1.158 −0.24 | 1.142 −0.44 | 1.095 −0.32 |
| far | $v_p$ | 0.986 +0.25 | 1.045 +0.15 | 1.006 +0.10 | 1.009 −0.01 | 1.034 −0.06 |
| | $v_s$ | 1.007 +0.10 | 1.029 −0.25 | 1.015 −0.04 | 1.014 −0.12 | 1.016 −0.07 |
| 1 km near | $v_p$ | 0.910 +0.46 | 0.943 +0.57 | 0.994 +0.14 | 1.001 −0.01 | 0.998 +0.14 |
| | $v_s$ | 0.930 +0.42 | 1.002 +0.06 | 1.003 +0.04 | 1.009 −0.03 | 1.000 +0.03 |
| 1 km far first, it 10 | $v_p$ | 1.062 −0.41 | 1.054 −0.78 | 1.056 −0.77 | 1.015 −0.22 | 1.066 −0.47 |
| | $v_s$ | 1.042 −0.49 | 0.980 +0.54 | 1.014 −0.25 | 1.009 −0.12 | 0.996 +0.10 |
| 1 km far first | $v_p$ | 1.032 −0.13 | 1.037 −0.67 | 1.055 −0.75 | 1.015 −0.22 | 1.065 −0.47 |
| | $v_s$ | 1.016 −0.13 | 0.978 +0.41 | 1.014 −0.21 | 1.010 −0.12 | 0.996 +0.10 |

- From the 250 m start, near and all end within 0.01 of each other in every band and part:
  the far offsets change nothing. $v_p$ improves only at 500–750 m (central 0.839), and $v_s$
  moves away from the truth below 750 m in every part, as on the 6 km parts with plain L2.
- Far alone moves both speeds by 5% or less over the whole section, but makes the west's
  $v_p$ worse just under the seafloor (1.449 at 500–750 m, 1.257 at 750–1000 m).
- The 1 km pair is scored against its own start, smoothed over 1 km. With the near offsets alone
  $v_p$ improves down to 1 km and $v_s$ down to 750 m, with positive cosines in every part (west $v_p$ 0.857 and
  0.915 at 500–750 and 750–1000 m; the west's $v_s$ at 750–1000 m is the one exception, 1.034
  −0.31), and nothing below 1 km moves by more than 1%. The misfit falls more slowly than from
  the 250 m start (80.4% against 61.4%) and is still falling 0.8–0.9% an iteration at 20.
- Far first from the same start turns $v_p$'s update away from the truth at every depth after
  ten iterations, in every part (cosines −0.22 to −0.78 over the whole section, errors up
  1.5–6.6%). Ten iterations with every offset then lower every offset's misfit by only 7.2% and
  leave $v_p$ worse than the start in every band over the whole section (1.015–1.065); only the
  east's top band ends better (0.986). $v_s$ moves little either way
  (0.978–1.016). The far arrivals' lag (0.17–0.43 s, see the checks) reaches half the 1.2 Hz
  wavelet's period of 0.83 s, so L2 most likely fits them to the wrong cycle.

**Decision.** At 1.2 Hz with L2, long offsets don't pay on this section: from the 250 m start
they add nothing that the near offsets don't, and from the 1 km start they are fitted a cycle
off and spoil the near offsets' work. The Marmousi2 studies keep the 4.5 km survey of the 6 km
parts. Using long offsets would need lower frequencies or a misfit of time shifts, run first;
neither has been tried. The `invert --gpu` host check (CPU plan's peak) is still to fix. In the
report: `sec:benchmarks:long-offset`.

**Reproduce:** `vibe-rations run --shots --gpu examples/marmousi2/long-offset-true.toml`, then
`vibe-rations invert --gpu <variant>.toml --out out/marmousi2/<variant>` for each (keep
`it5/`, `it10/`, `it15/` copies beside the result for the scores by iteration), then `just
marmousi2-study long_offset_by_region`. The 1 km start: `vibe-rations extrude <segy> --input-spacing
1.25 --speed-scale 1000 --rho-scale 1000 --spacing 25 --smooth 1000` into
`examples/marmousi2/25m-smooth1000`.

## 2026-12-11 — Newton's steps after L-BFGS's on the disk

**Question.** Can steps on the exact Hessian, taken from where L-BFGS has got to, take the
parameters apart that L-BFGS leaves tangled? The idea (Vegard's, 2026-12-08): invert with
L-BFGS first, then fine-tune or probe with the full Hessian, and see whether $\rho$'s cross-talk
comes apart from $v_s$.

**Method** (`studies/hessian_study/disk_probe.rs`, `just hessian-probe <case>`, 88527a9). The
disk of the 2026-12-01 entry at 20%, seen from the top (8 shots), where 200 iterations of
L-BFGS left $\rho$'s cross-talk at 0.47, and from every side (32 shots), where they left it at
0.050. Each case runs those 200 iterations again (checked against the report's
`top_20_lbfgs.csv` or `edges_20_lbfgs.csv` at every iteration; all matched), then spends about
480 gradient runs more in one of three ways: truncated full Newton or truncated Gauss–Newton
(`Inversion::newton_iterate`: preconditioned conjugate gradients, at most 20 products a step to
a relative residual of 0.01), or more L-BFGS as the control. Work is counted in gradient runs
over the shots from the disk's measured costs (a forward run 0.25, a Gauss–Newton product 1.70,
a full one 2.88). Besides the earlier scores: the cosines of $\rho$'s change with $v_p$'s and
$v_s$'s errors, which are large where $\rho$ took up what the other missed, and the 3 × 3
blocks (Gauss–Newton and full) between bumps of the three parameters at four points, at
L-BFGS's model and at each case's last. The study copies the disk's set-up so that
`studies/hessian_disk.rs`, which the report's experiments depend on, stays as it was. Run
niced on one to five threads of gauss and noether beside the report's reruns (8–11 December);
the top's L-BFGS control ran on both machines and came out the same bit for bit. Gauss–Newton
from every side was left out once the top showed it takes full Newton's steps.

**Results.** *From the top, at the same work* (misfit relative to the start's):

| After L-BFGS's 200 iterations | Work | Misfit | $v_p$ error | $v_s$ error | $\rho$ cross-talk |
|---|---|---|---|---|---|
| (the starting point) | 251 | $1.54 \times 10^{-3}$ | 0.680 | 0.715 | 0.473 |
| Gauss–Newton, 14 steps | 745 | $8.16 \times 10^{-4}$ | 0.638 | 0.681 | 0.440 |
| full Newton, 9 steps | 781 | $9.49 \times 10^{-4}$ | 0.651 | 0.692 | 0.449 |
| L-BFGS, 382 iterations more | 732 | $1.61 \times 10^{-4}$ | 0.518 | 0.560 | 0.333 |
| Gauss–Newton, 2 steps of 100 products | 594 | $5.46 \times 10^{-4}$ | 0.587 | 0.640 | 0.408 |
| L-BFGS at the same work | 594 | $2.58 \times 10^{-4}$ | 0.541 | 0.590 | 0.364 |

L-BFGS wins on every score. It reaches Gauss–Newton's final scores at 310–373 gradient runs
and full Newton's at 292–339: the curvature steps' 490–530 runs bought what L-BFGS gets from
40–120. Solved harder, with 100 products a step, Gauss–Newton does much better than with 20,
but L-BFGS still reaches its scores at 425–451 runs: its 343 runs bought what L-BFGS gets
from 174–199.

*Full Newton is Gauss–Newton here.* Step for step the two agree to three or four digits in the
misfit and every score (after 9 steps $9.488 \times 10^{-4}$ against $9.495 \times 10^{-4}$, $\rho$
0.4486 against 0.4486). At L-BFGS's model the full and Gauss–Newton blocks agree to three
decimals (the largest difference $4 \times 10^{-4}$ of $\sqrt{H_{aa}H_{bb}}$; $1.7 \times
10^{-3}$ at the last models). The residual is small enough that the second-order part is
negligible, so a full product only costs 1.7 times as much. No inner solve met negative
curvature.

*Twenty products are too few.* Every 20-product solve used all 20 and ended with a relative
residual of 0.70–1.16, alternating step by step. The Rayleigh quotients of the conjugate
gradients' directions run from 19–31 for the first to 0.6–1.0 for the last ten, still
falling: 20 products reach the Hessian's strong directions only. The steps are right but
short: their quadratic model predicts the misfit's fall to three or four digits. With 100
products the quotients fall to 0.11–0.13 (a spread of 144–173 against 32–53) and are still
falling at the hundredth: the system is worse conditioned than 20 products show. The first
100-product step still ended at a residual of 1.05, and its quadratic model promised twice
the fall that came ($-3.1 \times 10^{-3}$ against $-1.5 \times 10^{-3}$, the step taken whole);
the second converged to 0.077 and promised $-2.5 \times 10^{-3}$ against $-2.2 \times
10^{-3}$.

*The coupling doesn't move.* At L-BFGS's model the blocks give $v_s$–$\rho$ correlations of
0.77–0.84 and $v_p$–$\rho$ of 0.17–0.25 at the four points; after Gauss–Newton with 20 or
100 products, full Newton or 382 more iterations of L-BFGS they are the same within 0.03 (at
the start, from the top, 0.83 and 0.23). The coupling belongs to the survey, not to the
model. $\rho$'s cross-talk falls slowly with every method, and per gradient run more slowly
with a properly solved Gauss–Newton system than with L-BFGS (0.473 to 0.408 in 343 runs,
against 0.364 for L-BFGS in the same). What is left lines up with $v_p$'s error (cosine
−0.23 to −0.27) and is nearly orthogonal to $v_s$'s (−0.07 to +0.01), whichever method.

*From every side* the same holds, closer run:

| After L-BFGS's 200 iterations | Work | Misfit | $v_p$ error | $v_s$ error | $\rho$ cross-talk |
|---|---|---|---|---|---|
| (the starting point) | 253 | $2.40 \times 10^{-6}$ | 0.233 | 0.150 | 0.0505 |
| full Newton, 9 steps | 782 | $9.79 \times 10^{-7}$ | 0.219 | 0.143 | 0.0436 |
| L-BFGS, 380 iterations more | 733 | $2.20 \times 10^{-7}$ | 0.188 | 0.129 | 0.0435 |

Newton is behind on the misfit (4.4 times L-BFGS's at the end), $v_p$ and $v_s$ all the way;
L-BFGS reaches its final misfit at 371 runs, $v_p$ at 328 and $v_s$ at 376. On $\rho$ alone
Newton leads until about 550 runs, by 0.0015 at most (0.0457 against 0.0471 at 429), and then
the two are level. Here too the full and Gauss–Newton blocks agree to three decimals, every
solve used all 20 products (residuals 0.45–1.64), the quotients reach 0.009–0.04 (spreads of
35–236), and no direction had negative curvature. The coupling is weaker than from the top
and just as fixed: $v_s$–$\rho$ 0.58–0.61 and $v_p$–$\rho$ 0.09–0.12 at L-BFGS's 200th model,
after Newton and after 580 iterations of L-BFGS (0.59 at the start). L-BFGS's $\rho$ is not
monotonic: it fell to 0.041 by iteration 100–120, rose to 0.050 by 200, and ends at 0.043.
What is left lines up with $v_p$'s error, here with the opposite sign to the top's (cosine
+0.28 at 200, +0.36 after Newton, +0.39 after L-BFGS), and less and less with $v_s$'s
(−0.19 to −0.16 and −0.04).

**Decision.** A negative result, and a clear one: from L-BFGS's model the Hessian's steps
don't take $\rho$ apart from $v_s$ any better than more L-BFGS does, from the top or from every
side, and they cost one and a half to thirteen times as much for the same gain. The
second-order part adds nothing there, since the residual is already small. The Gauss–Newton
system is too ill-conditioned for a short solve to reach the weak directions where $v_s$ and
$\rho$ trade off; a long solve reaches further, but each product costs 1.7 gradient runs to
an L-BFGS iteration's 1.3, and conjugate gradients start afresh every step where L-BFGS keeps
its pairs. The trade-off itself, $v_s$–$\rho$ at about 0.8 from the top and 0.6 from every
side, is the survey's: the blocks give the same numbers at the start, at L-BFGS's model and
after every continuation, so no optimiser removes it. What the Hessian does here is measure
it (the blocks, and the posterior of 2026-12-02), not undo it. It stays a probe in this work,
not an optimiser.

**Reproduce:** `just hessian-probe <case>` for `top_20_newton`, `top_20_gn`, `top_20_lbfgs`,
`edges_20_newton` and `edges_20_lbfgs`, and `PROBE_PRODUCTS=100 PROBE_WORK=300 just
hessian-probe top_20_gn` for the long solves (in its own directory, as it writes where
`top_20_gn` does). Here they took 8–17 hours each from the top and 45 hours for Newton from
every side, on one or two niced threads of a busy gauss or noether, and 7 hours for the edges'
control on five; a top case should take one to two hours on an idle gauss. With
`PROBE_CHECK=report/data/hessian/disk-top/top_20_lbfgs.csv` (or `disk-edges/edges_20_lbfgs.csv`)
each checks its first 200 iterations against the report's.

## 2026-12-13 — Marmousi2: remedies for cycle skipping at long offsets

**Question.** From the start smoothed over 1 km, the long-offset survey's far offsets turned
$v_p$'s update away from the truth: their first arrivals lag 0.17–0.43 s, up to half the
1.2 Hz wavelet's period, and L2 fits them a cycle off (the entry "Marmousi2: long offsets
over the whole section"). Which of the usual remedies lets the far offsets help from that
start, and does any of them change what the 250 m start gets?

**Method.** The same survey, grid, record, observed traces, cards and scoring
(`long_offset_by_region`, now `region_table` over the variants of both starts), every
variant 20 L-BFGS iterations, as the controls `long-offset-1km` (every offset, plain L2,
new) and `long-offset-1km-near`:

- *grow* (offset continuation): 7 iterations within 4.5 km, 7 within 9 km, 6 on all;
- *early* (early arrivals first, after [@sheng2006]): 10 iterations keeping only what
  arrives before the lines $|x|/1700 + 2.0$ s, $|x|/3000 + 3.05$ s and $|x|/4000 + 3.6$ s
  (whichever is earliest, tapered over 0.42 s), then 10 on the whole record. Every
  observed first break lies 0.93 s or more before the window's line;
- *shift* (traveltimes first, [@luo1991]): 10 iterations of the cross-correlation
  time shifts within that window, `max_shift = 0.6` s, then 10 of L2;
- *low* [@bunks1995]: 10 iterations low-passed at 0.6 Hz, then 10 as recorded;
- *envelope*, *wasserstein*, *awi* (new misfits, `src/misfit.rs`; [@bozdag2011; @wu2014;
  @engquist2014; @warner2016]): 10 iterations of the misfit on
  every offset, then 10 of L2; AWI's filters reach 1 s either way;
- *tomo* (a better start): 20 of L2 from the 1 km start corrected by first-arrival
  traveltime tomography (`tomography_start`).

The first four and *tomo* use code that was there; the misfits and the tomography are new.
The misfits' inversion gradients match extrapolated finite differences to 6.1e-6 (envelope,
$h = 5 \times 10^{-3}$), 1.3e-4 (transport, $h = 5 \times 10^{-4}$: its softplus over 2e-3 of
the largest sample curves the misfit at that scale) and 6.3e-7 (AWI, $h = 10^{-3}$). On a
Ricker delayed 0–0.4 s at 5 Hz, W₂ and AWI rise all the way where L2 turns over a period
off. On the host they cost 0.6 (transport), 1.0 (envelope) and 6.4 ms (AWI, 500 lags) a
trace of 3501 samples with the derivative, on one cloud core; the traces are spread over the
threads.

The tomography (`studies/marmousi2_study/tomography.rs`): fast-sweeping eikonal
[@zhao2005] on the section refined twice, rays traced down the times' gradient, times summed along
them (within 0.15% of a linear gradient's closed form where the first-order eikonal is
0.4–1.9% late), Gauss–Newton steps on the slowness below 500 m smoothed over 500 × 250 m and
solved by CGLS; $v_s$ at the start's $v_p/v_s$. Its data are first breaks picked alike in the
observed traces and in the 1 km start's own (`run --shots`), so the wavelet's onset cancels.
Three versions were tried (`TOMOGRAPHIES`, `TOMOGRAPHY_VERSION`): onsets at $10^{-2}$ of the
envelope's largest, six steps of at most 10%; onsets at $10^{-3}$ or 30 times the noise,
twenty steps of at most 25%; and the same picks' first envelope peaks. Which one starts the
inversion was decided before any inversion ran from it, by a rule fixed before the check:
`tomography_check` picks first-arrival peaks alike in the observed traces and in each start's
own, and the start with the fewest traces half a period (0.42 s) or more off wins, then the
lowest rms. All three rebuild from the repository to the same bytes on gauss.

**Results** (vp's error ratio against the 1 km start, the whole section, by depth
under the seafloor 500–750, 750–1000, 1000–1500, 1500–2500, 2500–3125 m; 20 iterations):

| Run | 500–750 | 750–1000 | 1000–1500 | 1500–2500 | 2500–3125 | misfit left |
|---|---|---|---|---|---|---|
| 1 km, near offsets (PR 45) | 0.910 | 0.943 | 0.994 | 1.001 | 0.998 | 80.4% |
| 1 km, every offset (new control) | 0.919 | 0.949 | 0.997 | 1.001 | 1.000 | 81.5% |
| 1 km, far first (PR 45) | 1.032 | 1.037 | 1.055 | 1.015 | 1.065 | 25.4%* |
| 1 km, offset continuation (grow) | 0.935 | 0.961 | 0.996 | 1.000 | 0.999 | 85.9%† |
| 1 km, early arrivals first (early) | 0.932 | 0.960 | 0.998 | 1.001 | 1.000 | 95.9%‡ |
| 1 km, time shifts then L2 (shift) | 0.883 | 0.918 | 0.961 | 0.983 | 0.995 | 91.0%§ |
| 1 km, below 0.6 Hz then L2 (low) | 1.004 | 0.983 | 0.997 | 1.001 | 0.998 | 87.5%¶ |
| tomography's start, before any FWI | 0.366 | 0.387 | 0.918 | 1.054 | 0.938 | |
| tomography's start, then L2 (tomo) | 0.345 | 0.384 | 0.911 | 1.052 | 0.939 | 73.6%# |
| 1 km, envelope then L2 | 1.007 | 0.978 | 0.990 | 1.002 | 1.002 | 93.8%** |
| 1 km, W₂ then L2 | 0.953 | 0.977 | 0.998 | 1.001 | 1.004 | 89.5%†† |
| 1 km, AWI then L2 | 0.977 | 1.008 | 1.050 | 1.030 | 0.987 | 89.8%‡‡ |

\* of the far-only stage's start. † of the first stage's start, 4.507 on every offset at
the end against the control's 4.304. ‡ 4.497 at the end; its windowed first stage left
86.2%. § of the L2 stage's start, 4.691 at the end; the time-shift stage left 93.6% of its
own. The time shifts' ten iterations then ten of L2 are the only FWI so far that improve
vp in every depth band (cosines +0.72, +0.77, +0.46, +0.22, +0.11), though they end with
more L2 misfit than the control: the control's lower misfit is the near offsets fitted
harder, not a better model. Early arrivals first end where the control does. ¶ of the L2 stage's start (5.254), 4.596 at
the end against the control's 4.304; the stage below 0.6 Hz left 95.3% of its own misfit and
turned vp away under the seafloor (error 1.055 at 500–750 m after it, cosines −0.52 and −0.33
at 500–1000 m, −0.51 to −0.63 by part), which the ten full-band iterations only undid: lower
frequencies from the same wavelet don't help here. vs ends near the control's (0.948 against
0.934 at the top, 0.976 against 1.000 at 750–1000 m; in the west 0.847 against 0.909).
Every offset with plain L2 turns nothing away from the 1 km start (cosines with the true update +0.44, +0.55, +0.08, −0.04, +0.03): the near
offsets' misfit dominates and the far offsets add nothing over 20 iterations. The
tomography's check: 794 of 5,769 traces half a period or more off from the 1 km start, 181
from the first version (rms 0.182 s), 868 from the second, 435 from the third, 53 from the
250 m start; so the first version starts `long-offset-1km-tomo`. The third fits its own
picks best (rms 0.261 to 0.129 s) and the waveforms worse: where its rays' times moved by
0.38 s (6–8 km), its traces' first peaks moved by about 0.6 s.
# Of its own start's misfit (3.265, against the 1 km start's 5.282). Twenty iterations of L2
from the tomography's start (16 Dec, 4 h 58 min on both cards) change its errors by 0.02 at
500–750 m (vs 0.615 to 0.593) and by under 0.01 deeper, cosines unchanged: in 3D the
start is the whole gain, and L2 moves little from any start in 20 iterations. The same run in
2D went on to 0.305 and 0.409 at 750–1500 m.
** Of the L2 stage's start (5.255), 4.931 at the end against the control's 4.304; the
envelope stage left 74.6% of its own misfit (16 Dec, 5 h 4 min). After it every band at
500–1500 m is within 0.03 of the start (vp 1.022 / 0.988 / 0.991, vs 0.981 / 0.970 / 0.984),
and the L2 stage ends there too: vs 0.963 / 0.970 / 0.984 / 0.972 / 1.022, against the
control's 0.934 / 1.000 at 500–1000 m, and vp worse than the control's at the top. The 2D
screen's vs gain at 500–750 m (0.729) doesn't show in 3D; its ranking, the envelope from 1 km
far behind the time shifts and the tomography, does.
†† Of the L2 stage's start (5.288), 4.730 at the end against the control's 4.304; the W₂
stage left 85.4% of its own misfit and changed the model by 2.4% at most (16 Dec, 5 h 7 min),
every band within 0.03 of the start after it. vs ends 0.951 / 0.987 / 0.989 / 0.976 / 1.022:
like the envelope, no better than the control (vp 0.919, vs 0.934 at 500–750 m).
‡‡ Of the L2 stage's start (5.303), 4.760 at the end against the control's 4.304; the AWI
stage left 87.3% of its own misfit (16–17 Dec, 5 h 7 min). It is the one misfit stage that
moved vp, and the wrong way: 1.031 and 1.051 at 750–1500 m after it (cosines −0.54 and
−0.59, −0.36 to −0.69 by part), which the L2 stage undid only above 1 km (1000–1500 m stays
at 1.050). vs ends 0.971 / 1.016 / 1.012 / 1.058 / 1.049.


**From the start smoothed over 250 m** (error ratios against that start, the whole section;
vp, then vs, at the same depths; 20 iterations):

| Run | vp 500–750 | 750–1000 | 1000–1500 | 1500–2500 | 2500–3125 | vs 500–750 | 750–1000 | 1000–1500 | 1500–2500 | 2500–3125 | misfit left |
|---|---|---|---|---|---|---|---|---|---|---|---|
| every offset (PR 45) | 0.919 | 1.001 | 1.021 | 1.014 | 1.011 | 1.036 | 1.114 | 1.147 | 1.133 | 1.089 | 62.9% |
| near offsets (PR 45) | 0.921 | 1.004 | 1.023 | 1.015 | 1.012 | 1.038 | 1.121 | 1.158 | 1.142 | 1.095 | 61.4% |
| offset continuation (grow) | 0.922 | 1.005 | 1.024 | 1.016 | 1.013 | 1.040 | 1.128 | 1.167 | 1.147 | 1.100 | 61.4% |
| early arrivals first (early) | 0.928 | 1.007 | 1.017 | 1.011 | 1.009 | 1.036 | 1.135 | 1.117 | 1.099 | 1.065 | 61.5% |
| early, after its window stage (it 10) | 0.915 | 0.981 | 0.999 | 1.001 | 1.000 | 1.006 | 1.048 | 1.010 | 1.000 | 1.000 | |
| time shifts then L2 (shift) | 0.906 | 1.013 | 1.017 | 1.012 | 1.008 | 1.024 | 1.083 | 1.101 | 1.092 | 1.059 | |
| envelope then L2 | 0.927 | 0.991 | 1.005 | 1.007 | 1.007 | 1.014 | 1.067 | 1.065 | 1.069 | 1.051 | 69.6% |
| envelope, after its own stage (it 10) | 0.994 | 0.992 | 0.990 | 0.998 | 1.000 | 0.976 | 0.983 | 0.972 | 0.978 | 0.995 | |

Misfit left is the whole record's L2 at the end against the start's 1.887 (the near
control's of its own offsets; grow's stages
left 74.4%, 88.6% and 92.4% of their own; early's window stage 50.8% of its windowed
misfit). From this start neither continuation nor the early window changes where L2 ends.
But after the early window's ten iterations vs had barely moved below 750 m, and vp was a
little better than at any finished run's end; the ten iterations on the whole record then
turned vs away as plain L2 does (cosines −0.20 to −0.44 below 750 m). So it is the later
arrivals that turn vs here, as in the central 6 km's slow seafloor waves (2026-11-25).
The time shifts and the envelope (16–17 Dec, 5 h 6 min; its own stage left 86.3% of its
misfit and changed the model by 2.4% at most) end with vs turned away least, 1.06–1.10 below
750 m against plain L2's 1.09–1.15, but turned away all the same; the envelope's vs improves
only in the west's top 1.5 km (0.855 / 0.975 / 0.974). The 2D screen had the envelope run
improving vs at every depth (0.743 / 0.996 / 0.903 / 0.816 / 1.005); in 3D its own stage did
that, by 2–3%, and the L2 stage after it took that back. `low` from this start was stopped
after 9 iterations on 15 Dec when the 250 m runs were trimmed (vp 1.045 at 500–750 m, vs
0.965 / 1.136 / 1.044 at 500–1500 m).

**The same survey in 2D, to screen remedies** (2026-12-15). Twenty 3D iterations take about
five hours on both cards, so the variants were run again on the section in 2D
(`long_offset_2d`: the same files, `points[1] = 1`, the same 9 shots and 641 receivers,
observed traces from the 2D truth). A 2D variant took 53–55 min on gauss's CPU (10
threads, 160 s an iteration), 67–77 min on noether's card (175 s) and 79–85 min on
gauss's card (223 s): 136,290 unknowns are too few to fill a card, and two runs on one card gave
only 1.08 times one. Every 2D run is the CPU's bits on either card. vp's error ratio, whole
section, 20 iterations, by the same depth bands; 3D beside it:

| From 1 km | 2D vp | 3D vp |
|---|---|---|
| near offsets | 0.581 / 0.599 / 0.685 / 1.022 / 0.940 | 0.910 / 0.943 / 0.994 / 1.001 / 0.998 |
| every offset (control) | 1.299 / 1.192 / 1.181 / 1.214 / 1.032 | 0.919 / 0.949 / 0.997 / 1.001 / 1.000 |
| far first | 1.446 / 1.321 / 1.427 / 1.261 / 1.193 | 1.032 / 1.037 / 1.055 / 1.015 / 1.065 |
| grow | 0.598 / 0.678 / 0.741 / 1.038 / 0.935 | 0.935 / 0.961 / 0.996 / 1.000 / 0.999 |
| early | 1.011 / 1.035 / 1.042 / 1.134 / 1.019 | 0.932 / 0.960 / 0.998 / 1.001 / 1.000 |
| shift | 0.370 / 0.380 / 0.483 / 0.940 / 0.870 | 0.883 / 0.918 / 0.961 / 0.983 / 0.995 |
| low | 1.125 / 0.912 / 0.857 / 1.110 / 1.064 | 1.004 / 0.983 / 0.997 / 1.001 / 0.998 |
| tomo start, then L2 | 0.374 / 0.305 / 0.409 / 0.882 / 0.857 | 0.345 / 0.384 / 0.911 / 1.052 / 0.939 (start 0.366 / 0.387 / 0.918 / 1.054 / 0.938) |

2D ranks the clear cases as 3D did: the time shifts best, far offsets first worst, near
offsets better than every offset (Spearman 0.75 over the seven runs at 500–750 m). But 2D
moves the model five to ten times as far, and plain L2 on every offset cycle-skips there
(vp 20–30% worse, misfit down to 53.9%), where in 3D it barely moved. Two reasons, neither
yet separated: a line source's amplitude falls as $1/\sqrt{r}$, not $1/r$, so the far
offsets weigh about $\sqrt{r}$ more in 2D's misfit; and in 3D one line of shots updates a
volume 41 nodes across, so the plane under the line moves less. So 2D says which way a
remedy pushes, not how far.

| From 250 m | 2D vp | 2D vs |
|---|---|---|
| every offset (control) | 0.815 / 0.903 / 0.904 / 0.973 / 1.162 | 0.892 / 1.262 / 1.291 / 1.282 / 1.563 |
| grow | 0.798 / 0.892 / 0.878 / 0.966 / 1.121 | 0.911 / 1.204 / 1.247 / 1.258 / 1.568 |
| early | 0.807 / 0.827 / 0.862 / 0.920 / 1.075 | 0.858 / 1.152 / 1.167 / 1.134 / 1.372 |
| shift | 0.790 / 0.922 / 0.869 / 0.957 / 1.044 | 0.936 / 1.044 / 1.054 / 1.090 / 1.251 |
| envelope, then L2 | 0.779 / 0.843 / 0.818 / 0.825 / 0.967 | 0.743 / 0.996 / 0.903 / 0.816 / 1.005 |
| W₂, then L2 | 0.801 / 0.898 / 0.836 / 0.851 / 1.030 | 0.823 / 1.030 / 1.007 / 0.901 / 1.083 |
| AWI, then L2 | 0.802 / 0.899 / 0.856 / 0.946 / 1.125 | 0.922 / 1.158 / 1.195 / 1.217 / 1.486 |

In 3D from 250 m every L2 variant turned vs away below 750 m (1.08–1.17); the time shifts
least (3D shift: vp 0.906 / 1.013 / 1.017 / 1.012 / 1.008, vs 1.024 / 1.083 / 1.101 /
1.092 / 1.059). 2D shows the same turn, larger, and the same order among the L2 variants.
The envelope's ten iterations then ten of L2 are the only run that improves vs at every
depth, and vp most below 1 km; W₂ comes next. AWI's own stage barely moved the model
(within 3% at every depth after ten iterations), so its run ends about where ten
iterations of plain L2 do (vp 0.801 / 0.903 / 0.861 / 0.956 / 1.128). The envelope and W₂ runs from 250 m were
dropped from the 3D queue on 15 Dec, before this screen.

**The second batch in 2D** (15–16 Dec): the 1 km start's misfits, offsets admitted by the
data, the Hessian's curvature as a check, and observed data that hold lower frequencies.

| From 1 km | 2D vp | 2D vs |
|---|---|---|
| every offset (control) | 1.299 / 1.192 / 1.181 / 1.214 / 1.032 | |
| envelope, then L2 | 0.954 / 1.087 / 1.008 / 1.164 / 1.033 | 0.729 / 1.002 / 1.052 / 0.998 / 1.116 |
| W₂, then L2 | 1.003 / 0.956 / 0.962 / 1.197 / 1.105 | 1.047 / 0.915 / 1.062 / 0.994 / 1.112 |
| AWI, then L2 | 1.299 / 1.149 / 1.114 / 1.229 / 1.069 | 1.363 / 0.806 / 1.134 / 1.009 / 1.061 |
| shift (above) | 0.370 / 0.380 / 0.483 / 0.940 / 0.870 | 0.892 / 0.985 / 0.996 / 1.000 / 1.012 |
| offsets admitted by the data | 0.367 / 0.447 / 0.574 / 0.955 / 0.881 | 0.903 / 0.966 / 0.997 / 0.985 / 1.021 |

From 1 km the envelope and W₂ keep L2 from turning vp away, but move it little (5% at most
at the top); the time shifts and the tomography's start take 60–70% of its error there. AWI's own stage again barely
moved the model (vp within 4% after ten iterations), and its run ends where plain L2 does:
in 2D, from either start, these matching filters (`max_shift` 1 s, white noise 1e-3) add
nothing. Admitting offsets by the data (`long_offset_2d_admitted`: five iterations of time
shifts, then L2 only on traces whose lag is under a quarter period, twice) admitted 0–5.4 km,
mostly 2–3 km each side, and ended where the time shifts alone do.

The Hessian's curvature by offset group (`long_offset_2d_curvature`, at each start, groups
within 4.5 km, 4.5–9 km and beyond 9 km) is not a clean check for cycle skipping. Down the
gradient, $d^T H d / d^T G d$ is positive in every group (0.04–0.74). Towards the truth it is
negative in seven of the nine, most at the 250 m start beyond 9 km (−0.94), where the traces
are within half a period; the misfit rises towards the truth only in two groups (1 km start
4.5–9 km, tomography beyond 9 km).

Observed data from a 0.6 Hz Ricker (the truth's sources too, `LONG_OFFSET_2D_FREQUENCY=0.6`),
then 20 iterations on them (L2 unless the row says otherwise); the last row is the 250 m
start's `low` on the 1.2 Hz data, for comparison:

| 0.6 Hz data | 2D vp | 2D vs |
|---|---|---|
| from 250 m, every offset | 0.867 / 0.964 / 0.911 / 0.960 / 1.052 | 0.559 / 0.740 / 0.842 / 0.915 / 1.088 |
| from 1 km, near offsets | 0.658 / 0.412 / 0.545 / 0.952 / 0.904 | 1.090 / 0.885 / 1.002 / 1.123 / 1.216 |
| from 1 km, every offset | 0.974 / 0.461 / 0.563 / 0.985 / 1.005 | 1.149 / 0.857 / 1.066 / 1.098 / 1.167 |
| from 1 km, time shifts, then L2 | 0.478 / 0.482 / 0.542 / 0.957 / 0.950 | 0.947 / 0.918 / 0.934 / 0.996 / 1.072 |
| 1.2 Hz data filtered below 0.6 Hz, then as recorded, from 250 m (`low`) | 0.802 / 0.845 / 0.834 / 0.879 / 1.070 | 0.750 / 0.973 / 0.911 / 0.978 / 1.245 |

From 250 m, data at 0.6 Hz recover vs above 1.5 km better than any 1.2 Hz run, the
envelope's included (which stays better deeper), at some cost to vp at the top, which a longer
wavelength resolves less well. From 1 km they are what plain L2 on every offset needed: at 1.2 Hz
it cycle-skips (vp 1.192 at 750–1000 m), at 0.6 Hz it takes half the error there (0.461),
though not at the top, where the west even gets worse (1.874 at 500–750 m). The 1 km start's
`low`, ten iterations on the 1.2 Hz traces filtered below 0.6 Hz, had done nothing of the
kind (vp 0.923 at 750–1000 m after them, against 0.538 after ten at 0.6 Hz): noise-free
traces filtered to a band are not data with their energy there. Why is not separated (a
guess: the filtered wavelet rings at its steep corner, which a 0.6 Hz Ricker doesn't). The
time shifts gain nothing from 0.6 Hz (vp worse at every depth, 0.478 against 0.370 at the
top; vs a little better at 750–1500 m), and the time shifts at 1.2 Hz still beat L2 at 0.6 Hz at every depth for vp. From 250 m, where
the traces start within half a period, the filtered stage does help: `low` keeps the L2
stage after it from turning vs away (0.973 / 0.911 / 0.978 below 750 m, against plain L2's
1.262 / 1.291 / 1.282), close to the envelope's, though its own stage barely moved the model
(vp within 9%, vs 0.910 / 1.096 / 1.057 / 1.041 / 1.151 after it).

**How long the record is** (2026-12-17; the maintainer asked whether 7 s let P and S cross
the whole section). First-arrival times through the true section (first-order fast sweeping
on its 25 m nodes, within 0.3% of a homogeneous medium's and 0.2% of a two-layer head wave's),
from the nine shots to all 641 receivers, counted from the shot; the 1.2 Hz Ricker peaks
1.0 s later (the default delay, $1.2/f_0$) and lasts about ±0.6 s (its side lobes down to 5%).
The diving P wave crosses 16 km in 5.52 s, so the record holds it whole at 5725 of the 5769
shot–receiver pairs, its tail cut only beyond 15.5 km. A diving S wave (converted under the
shot, S wherever it is in rock) needs 11.9 s to cross 16 km (1.9–3.0 s at 1 km, 5.6–7.7 s at
4 km, 7.9–9.0 s at 8 km), slowed at both ends by the seabed's 300–350 m/s, so the record holds
it whole only within 2–4 km (1733 pairs). The fastest wave that is S at a receiver, the water
wave converted under it, takes offset/1500 m/s + 0.07 s (10.75 s at 16 km) and fits within
8 km. The observed 3D traces agree: in their last 0.5 s lies 0.3% of the energy within 2 km,
5–6% at 2–8 km, and 65%, 44%, 22% and 69% in the 2 km bins from 8 to 16 km, where nearly every
trace is still above 10% of its peak in the last 0.25 s. So the far offsets in every run above
held the first P arrivals and the start of what follows them, cut by the record's end, and
almost no S: what they showed is about those, not about S at long offsets. The 0.6 Hz data
are cut sooner (their Ricker peaks at 2.0 s, so even P is whole only within 8–9 km), which
makes their "every offset" partly a nearer-offset run: part of its gain may be that. Holding
the diving S wave end to end needs about 14 s at 1.2 Hz and 16 s at 0.6 Hz, twice the steps;
`LONG_OFFSET_2D_DURATION` sets the 2D screen's record.

**The same 2D runs with 14 s** (2026-12-17, the maintainer's choice). A 14 s record changes no
verdict: the S waves the far offsets lacked rescue L2 from neither start, and every run ends a
little worse. Six variants were run again in 2D with a new 14 s truth (gauss's card, noether's
card, gauss's CPU; 460, 380 and 300–330 s an iteration, twice the 7 s runs'). Whole section
after 20 iterations, error ratios at 500–750/750–1000/1000–1500/1500–2500/2500–3125 m, 7 s
in brackets (the tomography's start scored against the 1 km start, as above):

| Variant (start) | vp, 14 s (7 s) | vs, 14 s (7 s) |
|---|---|---|
| every offset (1 km) | 1.170/1.121/1.276/1.203/1.045 (1.299/1.192/1.181/1.214/1.032) | 1.312/0.732/1.193/1.065/1.143 (1.357/0.762/1.177/1.016/1.059) |
| near offsets (1 km) | 0.725/0.732/0.821/1.079/0.952 (0.581/0.599/0.685/1.022/0.940) | 1.191/0.923/1.110/1.034/1.053 (1.136/0.971/1.117/1.038/1.051) |
| time shifts, L2 (1 km) | 0.393/0.446/0.548/0.937/0.880 (0.370/0.380/0.483/0.940/0.870) | 0.917/0.985/1.005/1.017/1.024 (0.892/0.985/0.996/1.000/1.012) |
| tomography, L2 (1 km) | 0.404/0.475/0.571/0.913/0.878 (0.374/0.305/0.409/0.882/0.857) | 0.613/0.697/0.940/1.077/1.039 (0.587/0.685/0.963/1.062/1.041) |
| every offset (250 m) | 0.858/0.947/0.910/0.987/1.120 (0.815/0.903/0.904/0.973/1.162) | 0.987/1.165/1.194/1.292/1.512 (0.892/1.262/1.291/1.282/1.563) |
| envelope, L2 (250 m) | 0.849/0.976/0.891/0.942/1.023 (0.779/0.843/0.818/0.825/0.967) | 0.984/1.089/1.033/1.046/1.178 (0.743/0.996/0.903/0.816/1.005) |

L2 on every offset from 1 km still skips a cycle. The two traveltime remedies still lead and
are now nearly tied. From the tomography's start the L2 now turns vp away at 750–1000 m (from
the start's 0.387 to 0.475, where with 7 s it went to 0.305), and gains 0.16 less at
1000–1500 m. Near offsets lose about 0.14 at every depth above 1.5 km. Most likely the longer
record lets more of the slow seabed waves and later arrivals into them, which turn vs away
from a start too fast under the seafloor; that is a guess, not tested. The envelope's vs gain
is gone: its envelope stage still lowers vs's error (0.92–1.00 after it, iteration 10), but
the L2 after it turns vs away below 750 m (1.03–1.18). That is still less than L2 alone
(1.17–1.51), as 3D found with 7 s. The misfits fall less (46–66% of the stage's start against
19–54%), since a longer record holds more late energy to fit. So the 7 s
record hid no remedy, and the 3D runs need no rerun. Logs: gauss
`/tmp/vr-screen2d-14s-logs.tgz` (sha256 2fac3b30…).

**Decision.** From the 1 km start two remedies help, and both work on traveltimes: a start
from first-arrival tomography (vp's error 0.35–0.38 of the 1 km start's above 1 km) and ten
iterations of time shifts before L2 (the only FWI run that improved vp at every depth). The
three new misfits don't help here. In 3D after ten iterations of the envelope or W₂ no
band's error has moved by more than 3%, and the L2 after them ends no better than L2 alone; AWI turns vp away below
750 m. From the 250 m start nothing tried keeps the later arrivals from turning vs away below
750 m; the time shifts and the envelope turn it least. So the misfits stay in the code
(exact gradients, tested, the same bits on every machine), but none is recommended for this
survey. Neither are the curvature check (its sign doesn't tell the skipped groups apart) and
offsets admitted by the data (no better than the time shifts alone), which stay as 2D
studies. The 2D section is a screen for direction, not size: it ranked the 3D runs alike, and
it was right that AWI ends where L2 does and that the envelope and W₂ trail the time shifts
from 1 km; but it moved the model five to ten times as far, and it promised a vs gain from the
envelope that 3D didn't give (and a 14 s record took away). After the screen the maintainer trimmed the 3D queue to the
1 km runs and the 250 m envelope (15 and 16 Dec). Open: L2 in 3D barely moves from any start
in 20 iterations (from the tomography's start by 0.02), so what limits the 3D steps (the
41-node width a line of shots updates, the preconditioner, the iterations) is the next
question; and observed data that hold 0.6 Hz, the screen's strongest remedy (plain L2 from
1 km went from 1.192 to 0.461 at 750–1000 m), have not been run in 3D.

**Reproduce.** `just marmousi2` for the model files, then the observed traces and the starts
as the entry "Marmousi2: long offsets over the whole section" says
(`out/marmousi2/long-offset-observed`, `25m-smooth`, `25m-smooth1000`). The tomography's
start: `vibe-rations run --shots --out out/marmousi2/long-offset-1km-shots
examples/marmousi2/long-offset-1km.toml`, then `just marmousi2-study tomography_start`
(`TOMOGRAPHY_VERSION` 1, 2 or 3; 1 is `CHOSEN`) and `just marmousi2-study tomography_check`.
Each 3D variant: `vibe-rations invert --gpu examples/marmousi2/<variant>.toml --out
out/marmousi2/<variant>` (each file's head has its command), here with `--worker "ssh
noether vibe-rations worker --gpu"` to spread the shots over both GTX 1080s (about 5 h a
variant), its model copied to `it5/`, `it10/`, `it15/` as it went; then `just
marmousi2-study long_offset_by_region` scores them all. In 2D: `LONG_OFFSET_2D=<variants>
just marmousi2-study long_offset_2d` (`LONG_OFFSET_2D_DEVICE=cuda` for a card,
`LONG_OFFSET_2D_FREQUENCY=0.6` for the 0.6 Hz data, `LONG_OFFSET_2D_DURATION=14` for a
longer record), `just marmousi2-study
long_offset_2d_admitted` and `just marmousi2-study long_offset_2d_curvature`; about an hour
a variant on six cores or a card. The record's length: `docs/analysis/long_offset_record.py
eikonal examples/marmousi2/25m`, `diving` the same, `data out/marmousi2/long-offset-observed`
(the standard library's Python, a minute each).

## 2026-12-14 — Gradients and the Hessian in a medium that attenuates

**Question.** Attenuation stepped forward only (2026-12-09): the adjoint, gradients,
inversions, the Born run and the Hessian refused a model with `qp` or `qs`. Can each take
such a model exactly, the quality factors held while $v_p$, $v_s$ and $\rho$ change, on the
CPU and on a GPU's kernels with the CPU's bits, and what does a medium with memory add to
each?

**Design.** Everything follows from the choice made for the forward run, that bulk and
shear relax apart, each mechanism remembering a strain rate: a relaxation $R$ then commutes
with its modulus, and the stress update is $\sigma \mathrel{+}= M_U\, R(e)$ with $R$ linear
in the strain rates' history. The continuous theory is in Fichtner and van Driel
[@fichtner2014]: the adjoint medium's rheology is the forward one's reversed in time, and
the kernels, $Q$'s too, come from the runs an elastic kernel needs. What follows is the
discrete form for this step, exact to round-off.

- *The adjoint* (`Adjoint::keeping`) is the forward step again on the residuals, its
  mechanisms' memory starting at rest. A pressure residual has to enter as a strain the
  relaxations take (`Solver::add_strain`, an impulse through the memory at once): entered
  as a stress alone it went through the unrelaxed modulus only, and the dot-product test
  came out at $2.7 \times 10^{-4}$ to $3.0 \times 10^{-3}$.
- *The gradient.* The filter moves to the adjoint side: a forward strain rate through $R$,
  summed against the adjoint strain, is the plain strain rate summed against what the
  adjoint run's own relaxations have made of its strain, which its stress update keeps
  (`Relaxed`, twelve arrays: the six strains through $R$ and through $\partial R / \partial
  s$, with $s = 1/Q$). So the forward run's memory is not needed on the way back. The
  adjoint step is taken in two halves round the correlations (`gradient_step`), and the
  sums are for the unrelaxed bulk modulus and twice the unrelaxed shear modulus, with five
  more for $1/Q$ where each modulus acts (`correlate_relaxed`, `Losses`).
- *The chain rule* (`relaxed_to_nodes`). The model's $\lambda$, $\mu$ are those of waves at
  the reference frequency. $\mu_U$ is $\mu$ times a stiffening that depends on $1/Q_s$
  alone, but with $Q_p$ held the bulk modulus's own $Q$ follows $v_p$ and $v_s$, so
  $\kappa_U$ and its $1/Q$ both move with the model (`Mechanisms::sensitivity`, an implicit
  derivative in double precision). Between nodes the shear modulus is the harmonic mean of
  four nodes' and its $1/Q$ their mean weighted by compliance, which moves with a node's
  $\mu$ wherever the four lose differently.
- *The free surface.* $\sigma_{zz} = 0$ fixes $\partial_z v_z$ there through the memory as
  it stands, so the velocities alone don't give the strain rate the stress update used: the
  forward step notes it, a plane a step, kept beside each replayed velocity
  (`Simulation::step_noting`).
- *Checkpoints only.* A step can't be taken back (the memory would grow as $e^{\omega
  t}$ [@komatitsch2016]), so gradients replay, and `--reconstruct`, `--surface` and
  `reconstruct = true` are refused in words. A checkpoint holds six arrays more a mechanism,
  so the default interval is $\lceil\sqrt{(3 + 2L) N}\rceil$, 1.73 times the elastic one
  with three mechanisms.
- *An inversion* holds $Q_p$ and $Q_s$ and replays, alone, on a card or over workers
  (protocol version 4 sends $1/Q$ with the model). Every shot steps one medium: the band
  $Q$ is held over and the reference frequency are the whole survey's
  (`Config::attenuation_band`), whatever a shot's own wavelet. The $v_p$ bound follows the
  unrelaxed speed.
- *The Born run* scatters what the forward step's relaxations made of its strain rates:
  $\delta M_U\, R(e) + M_U\, \delta s\, \partial_s R(e)$, the second where $1/Q$ moves with
  the model (`MaterialChange::add_relaxed_stress`). On a free surface the share $\sigma_{zz}$
  would gain is taken up by the $e_{zz}$ that cancels it, through the node's relaxations
  (`Solver::hold_surface`).
- *The Hessian's products* keep each adjoint step's relaxed strain alone, which the changed
  adjoint run scatters, and sum it for the correlations. The changed run's kept strain
  gains $\delta s\, \partial_s R$ and $\delta s\, \partial_s^2 R$ of the adjoint step
  (`add_loss_change`), and the change of the chain rule's factors needs the second
  derivatives of $\kappa_U$ and its $1/Q$ (`Mechanisms::curvature`).
- *Between nodes* (`hessian_block`) the gradient run keeps at the positions what the
  forward steps' relaxations made, and the adjoint run's. One term has no elastic
  counterpart: the gradient's sums themselves change with the model, through $1/Q$ of the
  relaxations the adjoint strain went through. A modulus's sum gains $\delta s$ times its
  sum for $1/Q$, and that one $\delta s$ times the strain rates summed against $\partial_s^2
  R$ of the adjoint strain (`Lossy::curved`, `Column::relaxed`).
- *On a GPU* the same, operation for operation. What a run's relaxations keep is one array
  of twelve values a padded node, since OpenCL promises a kernel only 1024 bytes of
  arguments and the arguments are 896 with it. Eight kernels more: `keep` (the update that
  keeps, sharing `relax`'s body), `impulse`, `correlate_relaxed`, `scatter_relaxed`,
  `loss_change`, `accumulate`, and for the Hessian between nodes `scatter_relaxed_at` and
  `correlate_relaxed_at`, whose gradient run reads its rows at the positions through the
  receivers' kernel; the sum against $\partial_s^2 R$ is then made on the host from those
  rows, in the CPU's order.

**Results.** Against the checks the elastic code passes, with $Q_p$ and $Q_s$ of their own
in every layer and the sphere ($Q_s$ 15–80):

| Check | With $Q$ | Without |
|---|---|---|
| Dot-product test of the adjoint | $3.2 \times 10^{-9}$ to $7.7 \times 10^{-8}$ | $\le 8.3 \times 10^{-8}$ |
| Gradient against extrapolated differences, $v_p$ / $v_s$ / $\rho$ | $\le 1.6 \times 10^{-5}$ / $6.9 \times 10^{-5}$ / $9.5 \times 10^{-6}$ | $\le 1.2 \times 10^{-5}$ / $7.4 \times 10^{-5}$ / $1.2 \times 10^{-5}$ |
| An inversion's gradient | $1.1 \times 10^{-5}$ | $4.9 \times 10^{-6}$ |
| Born run against differences of the traces | $\le 1.1 \times 10^{-4}$ | $\le 1.6 \times 10^{-4}$ |
| The gradient as the Born run's transpose | $\le 2.7 \times 10^{-8}$ | $\le 1.6 \times 10^{-7}$ |
| Hessian's product against differences of the gradient | $\le 3.1 \times 10^{-5}$ | $\le 6.3 \times 10^{-5}$ |
| Hessian between nodes against the products | $\le 1.0 \times 10^{-7}$ | $\le 2.1 \times 10^{-7}$ |

So nothing is lost to the memory: each is as exact as its elastic twin. Each term a medium
without $Q$ hasn't got was left out once, and its check failed:

| Left out | Check | Error |
|---|---|---|
| The bulk modulus's $1/Q$ following the speeds | gradient, $v_p$ | $1.2 \times 10^{-2}$ |
| The shear positions' $1/Q$ following $\mu$ | gradient, $v_s$ (walls and water) | $4.4 \times 10^{-4}$ |
| The stiffening to the unrelaxed moduli | gradient, $v_p$ | $1.4 \times 10^{-2}$ |
| The noted $\partial_z v_z$ on the free surface | gradient | $9.9 \times 10^{-2}$ |
| $\delta s$'s share in what the changed adjoint run keeps | product | $1.5 \times 10^{-4}$ |
| The second derivatives of $\kappa_U$ and its $1/Q$ | product | $1.4 \times 10^{-4}$ |
| The change of the chain rule's factors | product | $2.4 \times 10^{-3}$ |
| The strain a free surface takes up of the changed run's sources | product, $v_p$ | $2.5 \times 10^{-3}$ |
| What the gradient's sums gain as $1/Q$ changes | block | $5.6 \times 10^{-3}$ |
| $\partial_s^2 R$ in that gain | block | $2.0 \times 10^{-4}$ |

The products' bound with $Q$ is therefore $8 \times 10^{-5}$, not the elastic check's $5
\times 10^{-4}$, which two of these would pass. With $Q$ the Gauss–Newton product is 1–3%
from the full one on these surveys, as without. An unscaled block is dominated by a node
next to a receiver and by $\rho$, so the library's block test scales by the Gauss–Newton
diagonal, where every node weighs alike.

*On the kernels*, run by the CPU (`cuda::Host`) and through PoCL's OpenCL, the gradient,
an inversion alone or beside the CPU, the Born run, the Hessian's products, an inversion's
Gauss–Newton and full products and its probes, and the Hessian between nodes are the CPU's
bit for bit, in the three cases with quality factors (water over rock under a free surface
with pressure receivers, a full space at order 4, a 2D grid at order 16) and a fourth with
a sphere of its own $Q$. The fourth is there because the layered cases can't see one term:
layers leave $1/Q$ the same at the four nodes around a shear position in a horizontal
plane, so its change with the moduli is zero there, and a kernel without that term passed
all three. Nineteen deliberate faults in the new kernels and in what the host makes of
their rows each fail a test now. The memory plan counts what a gradient and an inversion
with $Q$ hold on a device byte for byte.

*On the cards* (gauss's and noether's GTX 1080s, the same evening, at `1dd2a4d`, in a gap
of the card queue): the library's fourteen card tests pass on both, through CUDA and
through OpenCL. Ten of them want the CPU's bits, the gradient's, the Hessian product's and
the Hessian between nodes' on seven models each, the three with quality factors and the
sphere among them (`verification/gpu`, ten of ten). The tutorial's gradient
(858 steps, 1.78 M nodes), made as it is and with $Q_p = 80$ and $Q_s = 40$ in both of its
models, is the same seven files from gauss's CPU, through CUDA and through OpenCL, and
costs (`attenuation/gradient-cards`):

| | elastic | three mechanisms | times, in time and memory |
|---|---|---|---|
| CPU, twelve threads | 70.7 s, 4.01 GiB | 102.6 s, 5.71 GiB | 1.45, 1.42 |
| card, CUDA | 17.1 s, 1.93 GiB | 29.3 s, 3.28 GiB | 1.71, 1.70 |
| card, OpenCL | 15.0 s, 1.93 GiB | 27.6 s, 3.28 GiB | 1.84, 1.70 |

The times are whole gradients', a card's opening included; the CPU's memory is what the run
held on the host, a card's what the plan counts on the device. The checkpoints lie 88 steps
apart with $Q$ against 51, as $\lceil\sqrt{(3 + 2L)N}\rceil$ has it, so a run holds fewer
checkpoints, each about three times the size, and a longer segment. The card makes a
gradient with $Q$ 3.5–3.7 times faster than the twelve threads, and the elastic one 4.1–4.7
times. On the CPU the gradient pays less for $Q$ than the forward run does (1.45 against
1.66 times the same evening, `attenuation/cards`), on the card a little more (1.71–1.84
against 1.64–1.67); why the CPU's gradient pays less wasn't traced. *Not measured:* a product of the Hessian
with $Q$ beside an elastic one.

**Decision.** A model that attenuates is taken by every route but the rebuilt ones, with
$Q$ held. $Q$ as an unknown is the next step and needs no new wavefield: its kernel is the
five sums for $1/Q$ the gradient already makes.

**Reproduce.** `cargo test --release --test physics attenuate` (the table's checks, with the
forward run's), `cargo test --release --lib attenuate` and `cargo test --release --lib cuda`
(no card needed). Through OpenCL without a GPU: PoCL as in AGENTS.md's note on OpenCL, then
`OCL_ICD_VENDORS=<dir> VIBE_RATIONS_OPENCL_REQUIRED=1 cargo test --release --lib cuda`.
From the command line: `vibe-rations gradient` and `invert` on a configuration with `qp` or
`qs` (`tests/cli.rs`, `gradient_takes_a_model_that_attenuates`,
`invert_takes_a_model_that_attenuates`), with `--gpu` on a card. On the host of a machine
with a card, the tests which need one (`VIBE_RATIONS_CUDA_REQUIRED=1
VIBE_RATIONS_OPENCL_REQUIRED=1` and the lib's test binary with `cuda`), and
`PATH=$PWD/target/release:$PATH python3 report/report.py run verification/gpu
attenuation/gradient-cards --no-build` (30 and 5 minutes).

## 2026-12-15 — An inversion in a medium that attenuates, against Born's solution

**Question.** With $Q_p$ and $Q_s$ held, the gradient, the Born run and the Hessian pass
their checks in a medium that attenuates (2026-12-14), but those checks set the solver
against itself: differences of its own runs. Does an inversion there follow theory? Its
linearisation about a homogeneous full space has a closed form with attenuation too. Is the
solver's gradient that theory's sensitivity, does its model follow the analytic Gauss–Newton
solution as the elastic inversion's did (2026-11-24, "The inversion against Born's
Gauss–Newton solution"), and what does the loss do to what the data determine? And what
does theory make of the same data inverted by a model that loses nothing?

**Method** (`studies/analytic_inversion/attenuating.rs`, a module of the elastic study,
whose three bodies it calls with its own survey and Jacobian). The survey of 2026-11-24 (77³
nodes at 15 m, three forces, eleven three-component receivers, 125 trilinear hats of $v_s$
around a Gaussian of +3% or +10%) in a full space with $Q_p = 40$ and $Q_s = 25$, three
mechanisms over 0.5–50 Hz, the speeds those at the wavelet's 10 Hz. The wavelet is centred
at $1.6/f_0$ = 0.16 s (a sum over frequencies takes it from $t = 0$, where it is then
$5 \times 10^{-10}$ of its peak) and 0.79 s are recorded, 433 samples of 1.82 ms. $\Delta t$,
the coefficients' band and the layers' speed are pinned at those of the start that
attenuates, and the same operator steps the medium without loss where the two are compared.
$Q_p$ is not $2 Q_s$: the bulk modulus's $1/Q$, $(v_p^2/Q_p - \tfrac43 v_s^2/Q_s) / (v_p^2 -
\tfrac43 v_s^2)$, would be 0.004 at the start and negative from +7% in $v_s$, where the
solver holds it at zero (no passive medium amplifies) and the model's dependence on $v_s$
has a kink that no linearisation follows. At 40 and 25 it is 0.013 and stays positive to
+19%.

*The theory.* By the correspondence principle the response at a frequency is the elastic
one with that frequency's complex moduli [@aki2002], so Born's approximation holds a
frequency at a time [@tarantola1988]: the Green's tensor is Stokes's solution with complex
speeds,

$$G_{ij} = \frac{1}{4\pi\rho\omega^2}\left[k_\beta^2\, g_\beta\, \delta_{ij} +
\partial_i\partial_j (g_\beta - g_\alpha)\right], \qquad g_c = \frac{e^{-i\omega r/c}}{r},$$

and a node's change scatters as a point moment $m_{ij} = h^3\,[\delta\lambda(\omega)\,
\theta\,\delta_{ij} + \delta\mu(\omega)(\partial_i u_j + \partial_j u_i)]$ of the forward
field, whose velocity at a receiver is $i\omega \sum_{ij} \partial_j G_{ni}\, m_{ij}$. The
model's speeds are those at the reference frequency and the quality factors are held, so a
relative change of $v_s$ at a node gives $\delta\mu(\omega) = 2\mu(\omega)$, and the bulk
modulus moves through its unrelaxed value and through its own $1/Q$, which follows both
speeds: both by central differences of `Mechanisms::unrelaxed` in double precision, not by
the chain rule that the solver's gradient uses. The moduli are those the scheme steps with
(`common::attenuating`: a trace's frequency $f$ meets them at $f/\sqrt{1 - (\pi f \Delta
t)^2}$), and each term is put where the staggered grid puts it ($\lambda$ and $\mu$'s
normal part at the nodes, a quarter of a node's $\delta\mu$ at each shear position around
it), as in the elastic study. Each hat's column of $J$ is summed over the 4913 nodes and
16 524 shear positions as spectra at 190 frequencies up to 60 Hz and taken to the samples'
times once; $J^\mathsf T$ of a residual comes at each place from the residual's spectra,
exactly. $J$ takes 5 s on four cores, where convolving Stokes's solution in time took a
minute on six.

*Checks without the solver* (in `just test`, under a second). The Green's tensor at complex
speeds against the point force's velocity of `common::attenuating`, written from Stokes's
solution another way: $1.0 \times 10^{-14}$; its gradient against differences of the tensor:
$2.5 \times 10^{-8}$. Born's response summed over frequency with real speeds against the
elastic study's, which convolves Stokes's solution in time, for a node (as the grid takes
it and as a point scatterer) and the twelve shear positions around it at the eleven
receivers: $3.3 \times 10^{-9}$. A node's $v_s$ moves the moduli as the solver's chain rule
has it (`Mechanisms::sensitivity`): $\delta\lambda$ to $3.9 \times 10^{-11}$, $\delta\mu$
against $2\mu$ to $2.5 \times 10^{-11}$; they are 8.9% from the elastic amounts.

The studies then run the elastic study's code: Born data against the solver's differences
at $\pm\varepsilon$, Gauss–Newton by damping, the solver's gradient against $J^\mathsf
T\delta d$, L-BFGS on the 125 hats and the inversion with every node free, 8 iterations
each at +3%, and the Gauss–Newton products. For the last question the data of the medium
that attenuates (the truth at +3%) are given to the same inversions in the medium without
loss, beside Gauss–Newton with the elastic $J$ on the closed forms' residual: the direct
waves' loss (Stokes's solution with complex speeds less the same with real ones) plus
Born's scattered waves with $Q$.

**Results.** *The start's traces* are 0.01% from Stokes's solution with the medium's complex
speeds (0.02% without loss, on the same operator), and 30.7% from the solution without loss,
with 72.6% of its norm. *What the loss does to the scattered waves:* Born's data for the
truth have 53.2% of the norm of those without loss and are 49.3% from them (cosine 0.977,
so not a scaling alone); $J^\mathsf T J$'s eigenvalues are 0.29 (the largest), 0.31 (the
median) and 0.21 (the smallest) of the elastic ones, its condition $5.3 \times 10^3$
against $3.8 \times 10^3$. The data determine the same unknowns, each about half as
strongly.

*Born against the solver's data differences* (the elastic study's numbers of 2026-11-24 in
brackets):

| Peak change | $\lVert\delta d\rVert$ / traces' | Born against the solver's | cosine | odd part against Born | even part / $\lVert\delta d\rVert$ | $J_\text{point}$ against $J_\text{grid}$ |
|---|---|---|---|---|---|---|
| +3% | 1.33% (1.81%) | 4.36% (4.91%) | 0.99934 | 0.21% (0.29%) | 4.49% (5.06%) | 0.85% (0.83%) |
| +10% | 4.21% (5.67%) | 14.5% (16.3%) | 0.99319 | 2.09% (2.57%) | 15.7% (17.9%) | 0.85% |

*Gauss–Newton* (error ratio, cosine; $\chi/\chi_0$ left in the solver's runs):

| Data, $J$ | $\mu$ = 0 | $10^{-4}$ | $10^{-3}$ | $10^{-2}$ | $\chi/\chi_0$ at 0 |
|---|---|---|---|---|---|
| Born, +3% or +10% | 0.00% | 0.23% | 1.77% | 9.6% (0.9962) | — |
| solver's, odd part, +3% | 0.66% (0.99998) | 0.69% | 2.01% | 9.8% | — |
| solver's, +3% | 14.0% (0.99034) | 13.2% | 10.7% | 9.2% (0.99693) | 0.15% |
| solver's, +3%, $J_\text{point}$ | 13.3% (0.99110) | 12.7% | 10.5% | 9.8% | 0.15% |
| solver's, odd part, +10% | 6.6% (0.99793) | 6.3% | 6.1% | 11.8% | — |
| solver's, +10% | 42.8% (0.91794) | 40.4% | 33.6% | 19.1% (0.98236) | 1.50% |

Row by row these are the elastic table's (0.76%, 15.3%, 14.6%, 7.6% and 46.4% undamped),
each a little smaller: the solver's own error in the scattered waves is 0.21% of them and
costs 0.66% of a Gauss–Newton model, and the nonlinearity costs the rest.

*The gradient and the first step.* The solver's gradient at the start against
$-J^\mathsf T\delta d$ at the support's 4913 nodes: 0.01%, cosine 1.00000, on the hats the
same, as without loss. So the gradient with the relaxations on the adjoint side, the loss
sums and the chain rule through the unrelaxed moduli is Born's sensitivity of the
visco-elastic medium, derived a frequency at a time with none of that. 72% of its norm lies
in the support (67% preconditioned; the preconditioner ranges from 255 to 660 there). The
inversion's first step against $J^\mathsf T\delta d$ in the support: cosine 0.98610; against
the preconditioned $J^\mathsf T\delta d$, 1.00000.

*Inversions with $Q$ held* (as the table of 2026-11-24):

| Iteration | On the hats: $\chi/\chi_0$ | error | cosine | against GN | Inversion: $\chi/\chi_0$ | error | cosine | whole grid |
|---|---|---|---|---|---|---|---|---|
| 1 | 97.4% | 87.7% | 0.900 | 91.3% | 24.4% | 71.0% | 0.868 | 81.7% |
| 2 | 3.19% | 35.3% | 0.937 | 40.8% | 7.06% | 60.7% | 0.885 | 76.9% |
| 3 | 1.54% | 31.0% | 0.955 | 36.6% | 4.09% | 57.7% | 0.894 | 75.2% |
| 4 | 0.57% | 25.5% | 0.969 | 31.5% | 3.05% | 55.6% | 0.903 | 73.8% |
| 5 | 0.38% | 22.3% | 0.976 | 28.8% | 1.85% | 50.5% | 0.924 | 70.3% |
| 6 | 0.21% | 17.2% | 0.986 | 24.5% | 1.71% | 46.6% | 0.939 | 67.9% |
| 7 | 0.08% | 11.9% | 0.993 | 20.3% | 1.21% | 47.2% | 0.938 | 67.7% |
| 8 | 0.05% | 8.1% | 0.997 | 17.2% | 1.00% | 46.4% | 0.941 | 66.8% |

Every line search took the full step at its first try. On the hats L-BFGS passes the
Gauss–Newton solution (14.0%) by the seventh iteration and reaches 8.1% with 0.05% of the
misfit left, where the elastic one reached 8.6% and 0.05%; with every node free the support
is 46% wrong with 1.0% of the misfit left (elastic: 47% and 0.59%). The inversion with $Q$
behaves as the elastic one, iteration by iteration.

*The same data and a model without loss.* The elastic start's residual against the data of
the medium that attenuates is 30.8% of its traces' norm: the direct waves' loss alone is
30.7%, and Born's scattered waves of the target 0.99%, thirty-one times smaller. The closed
forms' residual is 0.14% from the solver's. Gauss–Newton with the elastic $J$ on it (error
ratio and cosine against the truth; the loss's share alone, as its norm over the truth's and
its largest change of $v_s$):

| $\mu$ | closed forms' residual | solver's | the two models apart | the loss alone | largest change |
|---|---|---|---|---|---|
| 0 | 6089% (0.118) | 6090% (0.118) | 0.11% | 6102% | 212% |
| $10^{-4}$ | 5824% (0.122) | 5825% (0.122) | 0.11% | 5836% | 202% |
| $10^{-3}$ | 4524% (0.151) | 4525% (0.151) | 0.12% | 4533% | 150% |
| $10^{-2}$ | 2114% (0.265) | 2114% (0.265) | 0.16% | 2124% | 56% |

Theory's answer to these data through an elastic operator is a model 61 times the truth's
size (21 times at the heaviest damping), all of it the loss's share, with changes of $v_s$
of up to 212%, and the target is lost in it. The solver's data give the same model to
0.11%. The elastic inversions on the solver's data, whose gradient is still the elastic
$-J^\mathsf T\delta d$ (0.05%, cosine 1.00000) with 9.9% of its norm in the support, where
72% lay with $Q$ held:

| Iteration | On the hats: $\chi/\chi_0$ | error | cosine | Inversion: $\chi/\chi_0$ | error | cosine | whole grid |
|---|---|---|---|---|---|---|---|
| 1 | 97.9% | 71.5% | 0.778 | 92.1% | 96.1% | 0.586 | 112% |
| 2 | 92.2% | 455% | 0.597 | 52.7% | 81.3% | 0.586 | 442% |
| 3 | 87.8% | 863% | 0.498 | 27.0% | 119% | 0.555 | 859% |
| 4 | 82.8% | 1344% | 0.435 | 14.2% | 190% | 0.521 | 1239% |
| 5 | 78.2% | 1831% | 0.399 | 6.77% | 303% | 0.464 | 1723% |
| 6 | 74.9% | 2234% | 0.378 | 4.89% | 373% | 0.428 | 1985% |
| 7 | 73.6% | 2406% | 0.374 | 4.01% | 454% | 0.377 | 2279% |
| 8 | 72.9% | 2483% | 0.370 | 3.24% | 469% | 0.360 | 2336% |

On the hats the misfit stalls at 73% (the last two line searches took 2 and 3 trials) with
the model 25 times the truth's size, on its way to Gauss–Newton's. With every node free the
misfit falls to 3.2%, by changes over the whole grid of 23 times the truth's norm, and the
support ends 4.7 times as wrong as the start. The elastic model explains the loss, not the
target, and the better it fits, the further it is from the truth.

*The Hessian's Gauss–Newton products with $Q$* (`products_against_born`, as "Against
Stokes's full space" of 2026-11-27): the inversion's product of the hats' nodal values,
taken back to the hats ($P^\mathsf T H P c$), against $J^\mathsf T J c$ with $J$ sampling the
model as the grid does, for the truth's Gaussian, the centre's hat and two random sets:
$1.9 \times 10^{-5}$, $3.9 \times 10^{-5}$, $2.8 \times 10^{-5}$ and $2.3 \times 10^{-5}$
(the quadratic forms to $8 \times 10^{-6}$–$3.9 \times 10^{-5}$), where the elastic products
were $1.6 \times 10^{-5}$–$2.8 \times 10^{-5}$ off; against the continuous Born integral's,
1.3–3.5% (elastic 1.3–3.3%), the grid's sampling of the model again.

*The same survey without loss, like for like* (`attenuating::lossless::`, added the same
day for the report). The elastic numbers in brackets above are those of the study of
2026-11-24, whose runs have their own time step, a wavelet at $1.2/f_0$ and 0.75 s of
record. Stepped instead by the operator of the medium that attenuates (its $\Delta t$, the
wavelet at $1.6/f_0$, 0.79 s), the medium without loss gives the same numbers to the digits
shown: the start's traces 0.02% from Stokes's solution; the odd part 0.29% from Born's and
the even part 5.06% of $\lVert\delta d\rVert$ at +3%; Gauss–Newton undamped 0.76% on the
odd part, 15.3% on the solver's data and 14.6% with $J_\text{point}$, 46.4% at +10%; the
gradient 0.01% from $-J^\mathsf T\delta d$; L-BFGS on the hats 8.6% with 0.05% of the
misfit left, every node free 47% with 0.59%; the products $1.6$–$2.8 \times 10^{-5}$. So
the comparison doesn't rest on the two studies' different records.

**Decision.** No change to the solver. With $Q$ held at its true values, an inversion in a
medium that attenuates stands against theory as the elastic one does: its gradient is Born's
sensitivity of the visco-elastic medium to $10^{-4}$, its Gauss–Newton products are
$J^\mathsf T J$'s to a few $10^{-5}$, the solver's error in the scattered waves is 0.2% of
them, and iterating recovers the target as well (8.1% against 8.6% on the hats). The two
derivations share only the medium's definition, the mechanisms' moduli, which the forward
run's closed forms test (2026-12-09). The loss about halves what the data say of each
unknown, so the same noise would cost about twice the model error; no noise was added here.
Leaving the loss out of the operator is not an approximation on such data: the residual an
elastic model must explain is thirty times the target's signal, theory's answer to it is a
model 61 times the truth's size, and the inversion with every node free fits those data to
3% by changes that have nothing to do with the target. So data that attenuate need $Q$ in
the operator, known or inverted for [@kamei2013]. An inversion that also estimated its
source's amplitude or wavelet would take up a part of the direct waves' loss; that wasn't
tried. $Q$ as an unknown stays the open question below, and this survey with its closed
forms is where its kernels can be checked first: the same sums over frequency give Born's
data for a change of $1/Q$.

**Reproduce:** `cargo test --release --test analytic_inversion attenuating:: -- --ignored
--skip lossless --nocapture --test-threads 1` on four cloud cores:
`scattering_and_one_step` (8 minutes), `iterations_against_one_step` (24 minutes),
`an_elastic_model_of_data_that_attenuate` (17 minutes) and `products_against_born`
(8 minutes); the medium without loss on the same operator, `attenuating::lossless::` in
place of `attenuating::` and no `--skip` (33 minutes); the three checks, in `just test`.
The report's experiments `attenuation/born-inversion` and
`attenuation/born-inversion-elastic` are those two commands, and its subsection "An
inversion against Born's solution" (in "A medium that attenuates") reads their numbers.

## 2026-12-18 — The quality factors as unknowns

**Question.** With $Q_p$ and $Q_s$ held, a medium that attenuates has an exact gradient, Born
run and Hessian (2026-12-14), and an inversion in it follows Born's solution (2026-12-15).
That entry ended on data that attenuate needing $Q$ in the operator, known or inverted for.
The gradient run already sums what a kernel for $1/Q$ needs. Can the inversion take $Q_p$
and $Q_s$ as unknowns from those sums alone? What should the unknown be and what bounds
does it need? Is the gradient for it exact, against differences and against theory? And
what do the full-space survey's data say about $1/Q_p$ and $1/Q_s$, beside $v_s$ and beside
each other?

**Method.** *The gradient* (`gradient::losses_to_nodes`, `Mechanisms::loss_sensitivity`,
`Gradient::loss`; the command line's `grad_inverse_qp.npy` and `grad_inverse_qs.npy`). The
gradient run with $Q$ makes five sums a node for $1/Q$ (`Losses`): for the bulk and the
shear relaxation at the node and for the shear relaxation at the three shear positions.
Until now `relaxed_to_nodes` spent them on the chain rule for $v_p$ and $v_s$. For the
quality factors themselves the model's density and its speeds at the reference frequency
are held, and a node's $1/Q_p$ and $1/Q_s$ reach the scheme in seven ways:

- the bulk modulus's own $1/Q$, $(v_p^2/Q_p - \tfrac43 v_s^2/Q_s)/(v_p^2 - \tfrac43 v_s^2)$,
  takes both, and the shear modulus's at the node is $1/Q_s$ itself;
- the unrelaxed moduli stiffen with the loss, since the speeds are those at the reference
  frequency: $\mu_U = \mu\,\sigma(1/Q_s)$ at the node, and $\kappa_U$ through the condition
  that fixes $v_p$, which takes both quality factors;
- at a shear position the modulus is the harmonic mean $H$ of four nodes' $\mu_U$ and its
  $1/Q$ their mean $\bar s$ weighted by compliance, and both move with a node's $1/Q_s$:
  $\partial H/\partial s_q = H^2 \mu_q'/(4\mu_q^2)$ and $\partial\bar s/\partial s_q =
  1/(\mu_q \Sigma) + (\bar s - s_q)\,\mu_q'/(\mu_q^2 \Sigma)$, with $\Sigma = \sum 1/\mu$
  and $\mu_q' = \mu\,\sigma'(s_q)$.

No kernel changes: the sums are the device's or the CPU's as before, and the chain is the
host's, in double precision. Where a node's bulk modulus is held lossless it feels $1/Q_p$
not at all, and a fluid nothing of $1/Q_s$.

*The unknown and its bounds* (`[inversion] parameters = ["qp", "qs"]`, `qp_range`,
`qs_range`, `Inversion::project_losses`). The unknown is the change of $1/Q$ itself, $x =
1/Q - 1/Q_0$, where the speeds' and the density's is the relative change. $1/Q$ is already
a ratio, the imaginary part of a modulus over its real part. A node that loses nothing at
the start has no relative change to make. And the data are nearly linear in $1/Q$, where
$Q$ itself would put a pole at the lossless end. The bounds are written as quality factors,
the smallest (5 or more, the fit's `MIN_Q`) and the largest (`inf` for nothing lost), and
kept as $1/Q$; left out, they run from nothing lost to twice the most the start loses. A
third bound couples the two: the bulk modulus's own $1/Q$ stays at or above zero, $v_p^2/Q_p
\ge \tfrac43 v_s^2/Q_s$. Below it `Mechanisms::unrelaxed` holds the bulk modulus lossless, as
no passive medium amplifies, and the misfit has a kink there beyond which it doesn't feel
$1/Q_p$. The projection applies it after the speeds' bounds: $1/Q_p$ rises as far as its
range goes, and $1/Q_s$ gives way for the rest. A start already beyond that edge is put on
it (a layer without `qp`, the nodes of an interface between water and rock), which is the
medium the scheme stepped anyway, and on the edge the derivative is the allowed side's.
$v_p$'s upper bound follows the smallest $Q$ the bounds admit, since the stability limit is
the unrelaxed medium's. Workers return the gradient for $1/Q$ with the rest (protocol
version 5), and the memory plan counts two more sums over the shots.

*Against differences* (`tests/physics.rs`). The four lossy models of 2026-12-14's gradient
check, $1/Q_p$ and $1/Q_s$ perturbed at every node outside the layers down the gradient, by
a tenth of themselves where a speed takes 1.6%, extrapolated. And the inversion's own
gradient for the unknowns, alone and beside the speeds, at $h = 4 \times 10^{-3}$ of the
unknown.

*A small inversion* (`an_inversion_finds_what_a_sphere_loses`). A sphere of 40 m radius with
$Q_p = 30$ and $Q_s = 18$ in rock of 90 and 70 ($36 \times 32 \times 26$ nodes at 10 m, two
forces and an explosion at 12 Hz on one side, receivers on the other and above), the speeds
right and held, four iterations for $Q_p$ and $Q_s$ from the rock alone. A second trial
gives the sphere $Q_p = 30$ and the rock's $Q_s$.

*Against theory* (`studies/analytic_quality.rs`, the module `attenuating::quality` of the
full-space study of 2026-12-15). The same survey ($77^3$ nodes at 15 m, three forces at
10 Hz, eleven three-component receivers, $Q_p = 40$, $Q_s = 25$) with the speeds held and
the changes of $1/Q_p$ and $1/Q_s$ on the 125 hats as unknowns, 250 in all. Born's data for
a node's change of $1/Q$ are the same sums over frequency with other $\delta\lambda(\omega)$
and $\delta\mu(\omega)$: central differences, over $10^{-6}$ of $1/Q$ either way, of the
complex moduli of the closed forms' medium (`common::attenuating::Medium`), which knows
nothing of the solver's chain rule. A check in `just test` sets the two against each other:
the moduli follow a node's $1/Q_p$ and $1/Q_s$ as `loss_sensitivity` has it to
$9.1 \times 10^{-11}$ and $2.2 \times 10^{-10}$. The truth is the elastic study's Gaussian
($\sigma$ = 45 m) of $+0.008$ in $1/Q_p$ and $+0.012$ in $1/Q_s$ at its peak ($Q_p$ from 40
to 30, $Q_s$ from 25 to 19), which keeps the bulk modulus's $1/Q$ above zero at the truth
and at its mirror image, the same change with the other sign, whose run splits the
scattered waves into their odd and even parts.

**Results.** *Against differences.* The gradient for ($1/Q_p$, $1/Q_s$): order 4
$7.5 \times 10^{-6}$, $7.2 \times 10^{-6}$; order 8 $3.9 \times 10^{-5}$,
$9.0 \times 10^{-6}$; between nodes $2.5 \times 10^{-5}$, $7.0 \times 10^{-6}$; walls and
water $3.7 \times 10^{-5}$, $1.1 \times 10^{-5}$ (the speeds' in the same runs:
$\le 6.9 \times 10^{-5}$). The inversion's: $3.0 \times 10^{-5}$ for the quality factors
alone (plain differences at $h = 4 \times 10^{-3}$ and $2 \times 10^{-3}$:
$6.4 \times 10^{-5}$ and $3.8 \times 10^{-5}$) and $1.9 \times 10^{-5}$ beside the speeds.
Each of the chain's terms was left out once, and the first model's check failed each time:

| Left out | Off by |
|---|---|
| The unrelaxed shear modulus's stiffening at the nodes | 0.64 ($1/Q_s$) |
| The same between nodes ($\partial H/\partial s_q$) | 0.55 ($1/Q_s$) |
| The unrelaxed bulk modulus's change | 0.81 ($1/Q_p$) |
| The bulk modulus's own $1/Q$ | 0.92 ($1/Q_p$) |
| The shear modulus's $1/Q$ at the nodes | 0.72 ($1/Q_s$) |
| The shear positions altogether | $6.0 \times 10^{-2}$ |
| Their mean $1/Q$ moving as the nodes' moduli stiffen | $3.1 \times 10^{-4}$ |

The parts are each as large as the whole. With the speeds held at the reference frequency,
more loss means stiffer unrelaxed moduli, so a modulus's change and the change of its $1/Q$
pull the misfit opposite ways and nearly cancel: without the shear positions' two terms the
gradient is 6% off, without one of them 55%. On the GPU's kernels run by the host the two
arrays are the CPU's bit for bit, and an inversion for the quality factors alone, over a
piped worker and on the kernels gives the same models, with water over the solid.

*The sphere.* Four iterations leave 14.8% of the misfit and bring the sphere's $1/Q_s$ from
100% to 77.4% from the truth (84.7, 77.8 and 78.7% on the way), while its $1/Q_p$ stays
where it started (99.5%); without the explosion 16.7%, 79.7% and 100.2%. P's loss is a
fourteenth of that misfit: the sphere with $Q_p$ alone starts at a misfit of
$6.5 \times 10^{-4}$ against $9.0 \times 10^{-3}$. It is a third of a P wavelength across
and half an S wavelength, and S spends 1.8 times as long in it losing 1.9 times as much a
cycle. Alone, $1/Q_p$ is found, slowly: four iterations leave 17.0% of that misfit and it
90.1% from the truth (94.0, 93.3, 92.9% on the way), with $1/Q_s$ in the sphere changed by
0.060 of what $1/Q_p$ should have changed by.

*Against theory: what the data see.* Born's data for a unit of $1/Q_s$ on a hat have 0.494
to 0.496 of the norm of those for a unit relative change of $v_s$ on the same hat (125
hats), so the absolute unknown is scaled as the speeds' relative one is. The two are not
alike: their cosine is $+0.147$ to $+0.160$. At the reference frequency a unit of $1/Q_s$
adds about $i\mu$ to the shear modulus where a unit relative change of $v_s$ adds $2\mu$,
so it scatters half as much, nearly a quarter of a period apart. A unit of $1/Q_p$ has
0.003 to 0.061 of $v_s$'s norm (0.035 on the middle hat), and cosines of $-0.056$ to
$-0.014$ with $1/Q_s$. For the truth's Gaussian the ratios are 0.496 and 0.012. In the
truth's Born data the part of $1/Q_p$ is 1.65% of their norm and the part of $1/Q_s$
99.96%. With $1/Q_s$ held, a change of $1/Q_p$ changes $\lambda$ alone ($\delta\mu = 0$
exactly), an isotropic scatterer that turns P into P and nothing else, and a point force's
far-field P wave is $(v_s/v_p)^2$, a third, of its S wave here. So three forces show these
receivers little of $1/Q_p$.

*The solver against Born.* The truth changes the solver's traces by 0.27% of their norm.
Born's data are 0.86% from that difference (cosine 0.99999), all of it nonlinearity: the
part of the solver's difference that is odd in the change is 0.07% from Born's, and the
even part is 0.86% of the difference. **The solver's gradient at the start is
$J^\mathsf T \delta d$ to 0.03% for $1/Q_p$ and 0.01% for $1/Q_s$** at the lattice's nodes
(cosines 1.00000), the same 0.01% as for $v_s$ on 2026-12-15, through a chain rule the
theory has none of.

*Gauss–Newton with Born's $J$.* $J^\mathsf T J$ of the 250 unknowns has eigenvalues from
$1.0 \times 10^{-5}$ to $4.9 \times 10^{-14}$, a condition number of $2.1 \times 10^8$
(the 125 of $v_s$ with $Q$ held: $5.3 \times 10^3$). The model's error over the truth's size, by
damping $\mu$ as a fraction of the largest eigenvalue:

| Data | $\mu$ | $1/Q_p$ | $1/Q_s$ |
|---|---|---|---|
| Born's | 0 | 0.00% | 0.00% |
| The solver's odd part | 0 | 3.76% | 0.09% |
| The solver's | 0 | 82.9% | 1.25% |
| | $10^{-8}$ | 18.5% | 1.25% |
| | $10^{-6}$ | 24.6% | 1.25% |
| | $10^{-4}$ | 61.2% | 1.47% |
| | $10^{-3}$ | 82.5% | 2.48% |
| | $10^{-2}$ | 96.2% | 10.1% |

$1/Q_s$ is found to 1.25% whatever the damping up to $10^{-6}$, and the solver's misfit of
those models is 0.01% of the start's. $1/Q_p$ has no damping that suits it: undamped, the
0.86% of nonlinearity in the data is amplified to 83% of its truth, and damped enough to
stop that, its own weak directions are damped away with it (Born's own data: 9.7% at
$10^{-8}$, 21% at $10^{-6}$, 61% at $10^{-4}$). Its best is 18.5%.

*The inversion as it runs* (`iterations_against_one_step`: every node free, preconditioned
by the illumination, eight iterations of L-BFGS for $Q_p$ and $Q_s$):

| Iteration | Misfit left | $1/Q_p$: error | cosine | $1/Q_s$: error | cosine | $v_s$, 2026-12-15: error |
|---|---|---|---|---|---|---|
| 1 | 24.0% | 99.96% | 0.288 | 70.9% | 0.864 | 71.0% |
| 2 | 6.98% | 99.96% | 0.117 | 60.8% | 0.882 | 60.7% |
| 3 | 4.10% | 99.96% | 0.100 | 57.8% | 0.892 | 57.7% |
| 4 | 3.09% | 99.94% | 0.107 | 55.8% | 0.901 | 55.6% |
| 5 | 1.81% | 99.88% | 0.148 | 50.4% | 0.925 | 50.5% |
| 6 | 1.71% | 99.79% | 0.187 | 46.4% | 0.940 | 46.6% |
| 7 | 1.17% | 99.80% | 0.188 | 47.1% | 0.938 | 47.2% |
| 8 | 0.97% | 99.77% | 0.200 | 46.3% | 0.941 | 46.4% |

The errors are those in the truth's support, over the truth's size, and the last column
is the inversion for $v_s$ with the quality factors held, on the same survey with every
node free (2026-12-15: misfit left 1.00%, cosine 0.941). **Iteration by iteration,
L-BFGS does with $1/Q_s$ what it did with $v_s$**, to 0.2 of a percent of the truth's
size: the same survey, the same Gaussian and a sensitivity half the size and a quarter of
a period apart give the same path. The misfit falls to under 1% while $1/Q_s$ is still
46% from the truth, its shape right (cosine 0.94) and its size spread over nodes the 125
hats don't have, as $v_s$'s was. $1/Q_p$ ends where it started, 99.8% from the truth, and
what has moved of it is barely like the truth (cosine 0.20).

*What the chain rule costs the host.* `unrelaxed` takes 0.30 µs a call, `sensitivity`
0.37, `loss_sensitivity` 0.40, the stiffening and its slope 0.06 (a cloud core). Both
chain rules keep the last node's medium, so a layered model pays nothing. Where every node
differs, as after an iteration for $Q$, the speeds' chain takes about 0.7 µs a node and the
losses' up to 1.4 µs, on one thread: two seconds a million nodes beside a gradient run of
minutes. Left as it is.

*On the cards* (gauss's and noether's GTX 1080s, the evening of 2026-12-18, in a gap of
the cards' queue: both lanes idle, a hold file placed for 7 minutes). The library's
fourteen card tests pass on both machines, through CUDA and through OpenCL (73 and 59 s).
The report's experiment `attenuation/gradient-cards` makes the tutorial's gradient as it
is and with $Q_p = 80$, $Q_s = 40$ by gauss's CPU, by CUDA and by OpenCL; the one with $Q$
now writes nine files, and all nine are the same by the three routes, `grad_inverse_qp.npy`
and `grad_inverse_qs.npy` among them (16 arrays compared over the two gradients, 57 MB).
The other seven's hashes are those of 2026-12-14, so the speeds' gradients are untouched.

| Gradient (858 steps, 1.78 M nodes) | CPU, 12 threads | CUDA | OpenCL |
|---|---|---|---|
| Elastic | 70.6 s | 16.4 s | 14.9 s |
| With $Q$, and now for $1/Q$ too | 103.0 s | 29.8 s | 28.0 s |
| The same on 2026-12-14, without the gradient for $1/Q$ | 102.6 s | 29.3 s | 27.6 s |

Each route is within half a second of its time four days before, which is also what the
elastic gradient's times differ by between the two evenings (17.1 s through CUDA then).
The chain for $1/Q$ and its two files cost that model nothing that shows.

**Decision.** The quality factors are unknowns of the inversion, as changes of $1/Q$, with
bounds written as $Q$ and the bulk modulus kept passive. Nothing changes for a model
without `qp` or `qs`, nor for an inversion that holds them. The gradient is exact against
differences ($\le 3.9 \times 10^{-5}$) and is Born's sensitivity to $3 \times 10^{-4}$,
on the CPU, on a device and over workers. On S-rich data $1/Q_s$ is as well determined as
$v_s$ is and barely like it (cosine 0.15), so the two can be told apart by the data's
phase; $1/Q_p$ is forty times weaker there for the truth's shape and takes its place among
the weak directions, so what an inversion says of $Q_p$ on such a survey is its start.
Judge the two apart, and don't read a $Q_p$ that hasn't moved as right. Not tried: the
speeds and the quality factors free together against theory (the Jacobians are there),
noise, and a survey that sees P.

**Stage 2, not done.** The Born run takes no change of $1/Q$, so the Hessian's products,
the Gauss–Newton diagonal's probes and Newton's steps refuse quality factors as unknowns
in words. A Born source for $\delta(1/Q)$ is the forward twin of `losses_to_nodes`, and the
full-space survey has the closed forms to check it against. (Since done: 2026-12-21.)

**Reproduce.** `cargo test --release --test physics attenuate` (the gradient's check
records `gradient_for_q`), `cargo test --release --test physics quality_factors` and
`sphere_loses` (the inversion's check and the sphere; the trial with $Q_p$ alone:
`loses_through_p_alone -- --ignored`), `cargo test --release --lib quality`,
`--lib losses` and `--lib bulk_modulus` (the refusals, workers and the kernels; the
chain's sensitivity; the projection), `cargo test --release --test cli quality`. The theory: `cargo test --release
--test analytic_inversion attenuating::quality:: -- --ignored --nocapture --test-threads 1`
on four cloud cores, `sensitivity_and_one_step` (5 minutes) and
`iterations_against_one_step` (15 minutes); its check runs in `just test`. The
report's experiment `attenuation/born-quality` is that command, and
`verification/identities` records the two checks against differences.

## 2026-12-20 — Marmousi2: the true top held fixed

**Question.** The true-top control (2026-11-28) left one run open. Hold the truth under the
seafloor fixed, so that the inversion can't trade with it: does the update below 750 m then
turn towards the truth? If it does, a shallow model from the data, then held, is the order
of work; if it doesn't, the remedy has to act on the misfit below the top.

**Method** (`studies/marmousi2_study.rs`: `fixed_true_top_l2`, `west_fixed_true_top_l2`).
`true_top_l2`'s start (the truth at 475–700 m, halfway at 725 m, the smooth start from
750 m) with `fixed_above = 750`, so the top and its halfway node stay as they start and only
the nodes from 750 m down move. Five L2 iterations, as before. On gauss's CPU with ten
threads, 5,798 and 5,962 s (915–940 s an iteration).

**Results.** After five iterations, error ratio and cosine with the true update against the
smooth start, and the misfit left of its own start's and of the smooth start's; the rows
with the top left free are the 2026-11-28 entry's:

| | L2 left | | 500–750 m | 750–1000 m | 1000–1500 m | 1500–2500 m | 2500–3125 m |
|---|---|---|---|---|---|---|---|
| central, top held | 51.1%, 17.3% | $v_p$ | 0.165, +0.99 | 0.954, +0.31 | 0.999, +0.07 | 0.999, +0.04 | 1.003, −0.21 |
| | | $v_s$ | 0.164, +0.99 | 1.013, +0.12 | 1.041, −0.05 | 0.994, +0.19 | 0.999, +0.23 |
| central, top free | 31.3%, 10.6% | $v_p$ | 0.235, +0.97 | 0.959, +0.28 | 1.002, +0.08 | 0.999, +0.05 | 1.004, −0.20 |
| | | $v_s$ | 0.226, +0.97 | 1.056, +0.10 | 1.076, −0.03 | 0.991, +0.19 | 0.998, +0.22 |
| west, top held | 14.4%, 4.7% | $v_p$ | 0.130, +0.99 | 1.346, +0.15 | 1.176, +0.23 | 0.997, +0.08 | 1.013, −0.34 |
| | | $v_s$ | 0.149, +0.99 | 0.935, +0.57 | 0.955, +0.36 | 0.999, +0.08 | 0.995, +0.31 |
| west, top free | 21.9%, 7.1% | $v_p$ | 0.284, +0.96 | 1.156, +0.14 | 1.030, +0.21 | 0.998, +0.07 | 1.007, −0.32 |
| | | $v_s$ | 0.289, +0.96 | 1.017, +0.43 | 0.938, +0.36 | 0.999, +0.07 | 0.997, +0.30 |

- *Held, the top stays the truth*, where left free it was spoilt. The data are then fitted
  less in the centre (51.1% of the start's misfit left against 31.3%) and more in the west
  (14.4% against 21.9%).
- *In the centre $v_s$ below 750 m still moves away, only less far.* Its error ratios are
  1.013 and 1.041 at 750–1000 and 1000–1500 m, against 1.056 and 1.076 with the top free
  and `l2`'s 1.095 and 1.070. From $r^2 = 1 - 2s\cos\theta + s^2$ the update is 0.32 and
  0.24 times as long as the true one, where the free top's was 0.45 and 0.37. It is
  shorter, and still at a right angle to the truth (cosines +0.12 and −0.05). $v_p$ gains a
  little at 750–1000 m (0.954, +0.31).
- *In the west the trade moves down.* $v_p$ ends at 1.346 and 1.176 at 750–1000 and
  1000–1500 m, against 1.156 and 1.030 with the top free and `west_l2`'s 0.988 and 0.986.
  What the free top took now goes into $v_p$ under it. $v_s$ gains at 750–1000 m (0.935,
  cosine +0.57, against 1.017 free) and holds at 1000–1500 m (0.955 against 0.938).
- Below 1500 m no band moves by more than 1.3%, as in every run before.

**Decision.** Holding the true top fixed doesn't turn the deeper update towards the truth.
In the centre $v_s$ still drifts away, only less far, and in the west $v_p$ takes up what the
top gave. So, by the 2026-11-28 entry's test, a shallow model from the data, then held, is
not worth building first. The remedy has to act on the misfit below the top: the soft-seabed
staging of the literature, $v_p$ before $v_s$ and $v_z$ before $v_x$.

**Reproduce:** `just marmousi2-study fixed_true_top_l2` and `west_fixed_true_top_l2`, about
1 h 40 min each on gauss's CPU, after `just marmousi2`.

## 2026-12-21 — The Born run and the Hessian for a change of Q

**Question.** The quality factors are unknowns of the inversion with an exact gradient
(2026-12-18), but the Born run took no change of $1/Q$, so the Hessian's products, the
Gauss–Newton diagonal's probes and Newton's steps refused them. Can the Born run take a
change of $1/Q_p$ and $1/Q_s$, and the products give rows for them, as exactly as for the
speeds? And does a Newton step for $Q$ then do what Newton's steps do for the speeds?

**Method.** *The Born run* (`born::Change::with_losses`, `MaterialChange::relaxing`). A
change of a node's $1/Q_p$ and $1/Q_s$, its speeds and density held, reaches the step in
the seven ways its gradient does (2026-12-18), run forward: the unrelaxed bulk and shear
moduli stiffen ($\delta\kappa_U$, $\delta\mu_U$ from `loss_sensitivity`), the bulk
modulus's own $1/Q$ moves with both quality factors, and between nodes the harmonic mean
$H$ of the shear moduli and their mean $\bar s$ weighted by compliance move with each
corner's $1/Q_s$:
$\delta H = H^2 \mu\sigma'(s_q)\,\delta s_q/(4\mu_q^2)$ and $\delta\bar s =
[1/(\mu_q\Sigma) + (\bar s - s_q)\,\mu\sigma'(s_q)/(\mu_q^2\Sigma)]\,\delta s_q$. One thing
had no array: the shear modulus's own $1/Q$ at a node is $1/Q_s$ itself, which the
deviators' relaxations take, and a change of it was never a source before. It is a new
array of the model change (`LossChange::deviator`), and the Born stress adds
$2\mu_U\,\delta s\,\partial R/\partial s\,\dot e$ for the two deviators only where it isn't
zero, so a change that holds $Q$ keeps its bits. The gradient's sums need nothing new.

*The products* (`hessian::Product::losses`, `add_lossy_factors_change`). Their rows for
$1/Q$ are `losses_to_nodes` of the two adjoint runs' sums, as the gradient's are of one.
The change of the chain rule's factors with the model now has second derivatives in the
quality factors too: of $F = \kappa_U/\rho$ and of the bulk modulus's $1/Q$ in
$(v_p^2, v_s^2, 1/Q_p, 1/Q_s)$, mixed and in the losses alone
(`Mechanisms::loss_curvature`), the stiffening's curve $\sigma''$ (`stiffening_curve`),
and at the shear positions $H\bar s$'s change with a corner's $\mu$ and $1/Q_s$. Density
alone changes no row for $Q$, since $F$ is of degree one in the squared speeds and the
bulk modulus's $1/Q$ of degree zero. The old `add_relaxed_factors_change` stays for a
change without $\delta(1/Q)$, so every product with $Q$ held is the same bits.

*On a GPU* (`scatter_relaxed`, `loss_change` in `kernels.cu`). A model change's share
`moved` is ten values a padded node, the tenth the deviators' change of $1/Q_s$, rather
than an eighteenth address in `Args` (896 of OpenCL's 1024 bytes). The two kernels follow
the CPU operation for operation, the deviators' term behind the same test for zero.

*The checks.* The Born run's and the products' physics tests take the gradient checks'
three lossy models (orders 4 and 8, walls and water under a free surface) with a change
of $1/Q_p$ and of $1/Q_s$ alone, at $h = 0.1$ of the start's $1/Q$, as the gradient's
check does. Each term was then left out, one at a time, and the checks run again.

**Results.** *The Born run against differences of the traces*, for $(1/Q_p, 1/Q_s)$:
order 4 $2.1 \times 10^{-4}$ and $5.5 \times 10^{-5}$, order 8 $2.2 \times 10^{-4}$ and
$5.2 \times 10^{-5}$, walls and water $2.4 \times 10^{-4}$ and $2.4 \times 10^{-4}$. The
gradient is its transpose to $1.3 \times 10^{-9}$–$1.8 \times 10^{-7}$. Here Richardson's
extrapolation doesn't help: the traces owe so little to $1/Q_p$ that the differences'
round-off doubles as $h$ halves ($2.1 \times 10^{-4}$ at $h$, $4.3 \times 10^{-4}$ at
$h/2$) and the extrapolation triples it ($5.7$–$7.6 \times 10^{-4}$). So the check takes
the smaller of the plain and the extrapolated errors where $Q$ changes, bounded at
$5 \times 10^{-4}$, as the speeds' is.

*The products against differences of the gradient.* The speeds' rows for a change of the
speeds are what they were ($1.2 \times 10^{-5}$, $2.8 \times 10^{-6}$,
$1.6 \times 10^{-5}$ at order 8). The new rows for $1/Q$ under the same changes:
$1.3 \times 10^{-5}$, $3.1 \times 10^{-6}$ and $1.6 \times 10^{-5}$ at order 8,
$1.8 \times 10^{-6}$ to $8.0 \times 10^{-5}$ with walls and water. For a change of the
quality factors, the speeds' rows and then the quality factors':

| Model | Change | Speeds' rows | Rows for $1/Q$ | Gauss–Newton apart |
|---|---|---|---|---|
| Order 8 | $1/Q_p$ | $7.5 \times 10^{-5}$ | $8.7 \times 10^{-5}$ | $2.4 \times 10^{-2}$ |
| Order 8 | $1/Q_s$ | $1.5 \times 10^{-5}$ | $1.6 \times 10^{-5}$ | $9.8 \times 10^{-3}$ |
| Walls and water | $1/Q_p$ | $4.1 \times 10^{-5}$ | $4.3 \times 10^{-5}$ | $1.2 \times 10^{-2}$ |
| Walls and water | $1/Q_s$ | $2.5 \times 10^{-5}$ | $9.0 \times 10^{-5}$ | $1.3 \times 10^{-2}$ |

For $1/Q_p$ the plain difference's error grows as $h$ halves ($7.5 \times 10^{-5}$,
$1.4 \times 10^{-4}$, extrapolated $1.9 \times 10^{-4}$): round-off again. For $1/Q_s$ it
falls as $h^2$ ($2.1 \times 10^{-4}$, $4.7 \times 10^{-5}$, extrapolated
$1.5 \times 10^{-5}$). The bound where $Q$ takes part is $2 \times 10^{-4}$, set by what
the terms are worth.

*Each term, left out* (the check's worst, against its bound):

| Term left out | Check | Worst |
|---|---|---|
| A node's own $1/Q_s$ in the deviators' Born sources | Born, $1/Q_s$ | 1.4 |
| The shear positions' change of $H$ and $\bar s$ | Born, $1/Q_s$ | 0.95 |
| The bulk modulus's $1/Q$ moving with the quality factors | Born, $1/Q_p$ | 1.1 |
| $F$'s second derivatives, mixed speed and loss | Products | $6.2 \times 10^{-3}$ |
| $F$'s second derivatives in the losses alone | Products | $2.0 \times 10^{-2}$ |
| The bulk $1/Q$'s mixed second derivatives | Products | $3.7 \times 10^{-3}$ |
| The stiffening's curve $\sigma''$ at a node | Products | $1.2 \times 10^{-3}$ |
| The stiffening's slope in $\mu$'s row at a node | Products | $1.5 \times 10^{-3}$ |
| At shear positions, the mean's own $1/Q_s$ | Products | $1.1 \times 10^{-3}$ |
| At shear positions, the weights' change with a corner | Products | $1.4 \times 10^{-3}$ |
| At shear positions, the stiffening's curve | Products | $9.4 \times 10^{-4}$ |
| The deviators in what the changed adjoint run keeps | Products | $1.5 \times 10^{-3}$ |

The smallest, $9.4 \times 10^{-4}$, is 4.7 times the bound and ten times the largest
error measured. On the kernels, five faults (the deviators' term left out of
`scatter_relaxed`, or $xx$'s loss read for $yy$; either deviator left out of
`loss_change`; no tenth value in `moved`) each failed the bit-for-bit test on the host's
compiler, which the kernels now pass with a change of $Q$ in every lossy case, and
through PoCL's OpenCL on all seven of the Hessian's cases.

*Against theory* (`studies/analytic_quality.rs`'s `products_against_born`, the full space
of 2026-12-18, speeds held). The inversion's Gauss–Newton products with $1/Q_p$ and $1/Q_s$
the unknowns, taken back to the hats, against $J^T J c$ with $J$ from Stokes's solution at
the medium's complex speeds:

| Change | Whole product | $1/Q_p$'s rows | $c^T J^T J c$ |
|---|---|---|---|
| The truth's, both | $2.0 \times 10^{-5}$ | $4.6 \times 10^{-4}$ | $5.38 \times 10^{-9}$ |
| A hat of $1/Q_p$ alone | $5.8 \times 10^{-4}$ | $7.8 \times 10^{-5}$ | $1.67 \times 10^{-11}$ |
| A hat of $1/Q_s$ alone | $3.9 \times 10^{-5}$ | $7.1 \times 10^{-4}$ | $4.59 \times 10^{-7}$ |
| Random, both | $2.2 \times 10^{-5}$ | $2.1 \times 10^{-4}$ | $5.46 \times 10^{-6}$ |

Wherever $1/Q_s$ changes the products are $J^T J$'s as closely as the speeds' are with $Q$
held ($1.9$–$3.9 \times 10^{-5}$, 2026-12-15). A hat of $1/Q_p$ alone the data feel
$3.6 \times 10^{-5}$ as much as one of $1/Q_s$, and its product comes to
$5.8 \times 10^{-4}$, most of it in the cross rows of $1/Q_s$. $1/Q_p$'s rows alone
agree to $7.8 \times 10^{-5}$–$7.1 \times 10^{-4}$, about as closely as its gradient
does to $J^T \delta d$ (0.031%). The products are exact for the run, so that is the run's
error against Stokes's solution, magnified in rows the data barely see.

*The inversion.* Gauss–Newton and full products with $Q$ among the unknowns are symmetric
to $1.3 \times 10^{-7}$ at zero residual and $4.2 \times 10^{-7}$ with one, the full
product 0.10 from Gauss–Newton's there (`hessian_products_are_symmetric_in_a_model_that_attenuates`,
now for vp, vs, ρ and for vs, ρ, qp, qs). Unit probes give the Gauss–Newton diagonal of
$1/Q$ to $2.2 \times 10^{-8}$. On a layered model with $Q_s$ of 50 and 80 against a truth
of 35 and 60, one truncated Gauss–Newton step for $1/Q_s$ alone (four products) takes the
misfit from $7.38 \times 10^{-6}$ to $5.63 \times 10^{-7}$, 7.6% of it, and a full Newton
step to $5.68 \times 10^{-7}$ (`probes_and_newton_steps_take_the_quality_factors`).

**Decision.** The Born run, the Hessian's products, the probes and Newton's steps take the
quality factors, on the CPU and on a device with the CPU's bits, and the refusals in
words are gone. A model or a change that holds $Q$ keeps every bit it had. Checks of a
change of $1/Q$ take the better of the plain and the extrapolated differences, as the
data owe so little to $1/Q_p$ that round-off sets the error. Against theory the products
for $Q$ are as close as the speeds' wherever $1/Q_s$ takes part. Not done: a card's run
of the new kernels (since done, 2026-12-23), and what a product for $Q$ costs. Rows and columns for $Q$ in the
Hessian's block between nodes (`hessian_block`, in ρ, λ and μ) came next (the entry
below).

**Reproduce.** `cargo test --release --test physics media_that_attenuate` (the Born run's
and the products' checks; `verification/identities` records `born_for_q`,
`born_transpose_for_q` and `hessian_for_q`), `cargo test --release --lib
the_sensitivities_change_with_the_losses`, `--lib inversion::` (symmetry, probes and
Newton), and `--lib cuda::tests::the_hessian` (the kernels on the host; with PoCL,
`OCL_ICD_VENDORS=<dir> VIBE_RATIONS_OPENCL_REQUIRED=1 … an_opencl_device_makes_the_solvers_hessian`).
The theory: `cargo test --release --test analytic_inversion
attenuating::quality::products_against_born -- --ignored --nocapture` (9 minutes on four
cloud cores), part of the report's experiment `attenuation/born-quality`.

## 2026-12-21 — The Hessian between nodes for a change of Q

**Question.** The Hessian's products take the quality factors (the entry above), but its
block between nodes (`hessian_block`, 2026-11-27, with $Q$ held since 2026-12-14) was in
ρ, λ and μ alone. Can it gain rows and columns for $1/Q_p$ and $1/Q_s$, each column one
more Born run, and agree with the products as closely as the speeds' part does?

**Method.** Where the model attenuates a node has five parameters, ρ, λ, μ, $1/Q_p$ and
$1/Q_s$ (`Block::parameters`; a side of $5n$ for $n$ nodes), and elsewhere three, so an
elastic block is the one it was. A column of $1/Q$ changes the node's own $1/Q$ by itself,
or by 0.01 where the node loses nothing, its speeds held (`column_change`,
`Change::with_losses`). Three things the speeds' columns never needed:

1. *The deviators' source.* A column of $1/Q_s$ changes the shear modulus's own $1/Q$ at
   its node, which the two deviators' relaxations take, so its Born stress adds
   $2\mu_U\,\delta s\,\partial R/\partial s\,\dot e$ for them (the entry above). The
   gradient run kept the derivative with respect to $1/Q$ of four strains at the
   positions round the nodes, the dilatation and three shears. It now keeps all six
   (`LOSSY`, the deviators last, so the first four are what they were), and
   `add_relaxed_stress_at` adds the deviators' source where $\delta s \ne 0$.
2. *The deviators' sum for $1/Q$.* A column's rows for $1/Q$ are `losses_to_nodes` of its
   Born run's five sums for $1/Q$, as a product's are. Four of them were summed at the
   positions already, and `correlate_relaxed_at` now sums the deviators' too.
3. *What the sums gain.* As the model's $1/Q$ changes, so do the gradient's sums
   (`Column::relaxed`, 2026-12-14). That gain now has the deviators' share, the adjoint's
   deviators summed against the relaxations' second derivative (`Lossy::curved`'s fifth),
   and it enters the rows for $1/Q$ as well as the moduli's.

The change of the chain rule's factors is the products' own, in a helper they share
(`add_lossy_factors_changes`). It takes the old `add_relaxed_factors_change` where a column
holds $1/Q$, so the speeds' columns keep their bits. On a GPU the kept rows are six a
position, a model change's share `moved` is thirteen values a position, the speeds' eight
and five for $1/Q$, and the kernels `scatter_relaxed_at` and `correlate_relaxed_at` follow
the CPU operation for operation. The host's `curved` makes five values a position from the
rows a device kept.

*The checks.* The library's test takes six nodes of a 2D disc that loses more than what is
round it, under a free surface and with pressure residuals, its misfit weighted so that
the residual is large. Each entry is per unit of the Gauss–Newton diagonal's root at its
ends. The physics test takes the two lossy 3D models of the products' check, order 8 and
walls and water, four nodes each. Each test compares every column with the product of
the same change, read at the nodes, and the Born-against-adjoint part with the product's.
On the kernels, the bit-for-bit tests on the host's compiler and through PoCL's OpenCL
compare every part of a block with the CPU's. Last, each new term was left out, one at a
time, and the tests run again.

**Results.** *Against the products*, over the whole matrix (in the physics test the
speeds' $12 \times 12$ part, as before) and over the entries where $1/Q$ takes part:

| Test | Whole | Its term | Where $1/Q$ takes part | Its term | Block's asymmetry |
|---|---|---|---|---|---|
| Library, 6 nodes in 2D | $1.6 \times 10^{-7}$ | $7.7 \times 10^{-8}$ | $1.8 \times 10^{-7}$ | $8.5 \times 10^{-8}$ | $1.9 \times 10^{-8}$ |
| Order 8, 4 nodes | $1.0 \times 10^{-7}$ | $2.1 \times 10^{-8}$ | $2.3 \times 10^{-7}$ | $2.1 \times 10^{-7}$ | $1.7 \times 10^{-9}$ |
| Walls and water, 4 nodes | $6.8 \times 10^{-8}$ | $4.4 \times 10^{-8}$ | $4.4 \times 10^{-7}$ | $2.8 \times 10^{-7}$ | $1.9 \times 10^{-9}$ |

The speeds' part is what it was with $Q$ held, to every digit printed. The products
themselves are $2.0 \times 10^{-7}$ from symmetric in the library's test, so the block
agrees with them to about their own round-off. The terms where $1/Q$ takes part are
further apart than the speeds' ($8.5 \times 10^{-8}$ to $2.8 \times 10^{-7}$, against
$5.7 \times 10^{-10}$ to $4.4 \times 10^{-8}$). We have not traced why.

*How the entries are weighed matters.* In the physics test the entries were first taken,
as in the library's, per unit of the Gauss–Newton diagonal's root. Walls and water then
came out 0.49 apart, and every one of the largest differences lay at the node on the
water's surface, in its $1/Q_p$. On the free surface a fluid node's plane-stress modulus
is zero, so its $1/Q_p$ changes nothing. Both sides' entries there are round-off, and the
diagonal's tiny root made them the largest of all. Taken per unit relative change of the
speeds and density and per unit of $1/Q$, the inversion's own unknowns, they agree as the
table shows.

*Each term, left out* (the library's test; its bound is $2 \times 10^{-6}$):

| Fault | Where $1/Q$ takes part | Block's asymmetry |
|---|---|---|
| No deviators' source at the positions | 0.74 | $1.3 \times 10^{-8}$ |
| No deviators' sum for $1/Q$ at the positions | 1.1 | $1.8 \times 10^{-8}$ |
| $2\mu$'s sum gains nothing from the deviators | 1.0 | 0.20 |
| The deviators' sum for $1/Q$ gains nothing | 1.2 | $1.8 \times 10^{-8}$ |
| The deviators' second derivative without $yy$ | 0.85 | $2.1 \times 10^{-8}$ |
| What the sums gain left out of the rows for $1/Q$ | 0.65 | $1.6 \times 10^{-2}$ |
| No change of the factors in the rows for $1/Q$ | 0.97 | 0.10 |
| The deviators' second derivative never steps | 1.2 | $1.8 \times 10^{-8}$ |
| A column of $1/Q$ with the held chain rule's factors | $1.7 \times 10^{-7}$ | 0.52 |

The last is shared with the products, so the two still agree, but both are then 0.52 from
symmetric, which that check catches. On the kernels, five faults each failed the
bit-for-bit test on the host's compiler: the deviators' source left out of
`scatter_relaxed_at`, the deviators' sum left out of `correlate_relaxed_at` or its two
rows swapped there, the host's `curved` without the deviators, and the deviators' memory
kept in each other's rows.

*The cost.* A column of $1/Q$ is one Born run, as a column of a speed is, so a block of
$n$ nodes takes $5n$ Born runs where it took $3n$. The gradient run keeps 60 bytes a
position and step in each direction, against 52 with $Q$ held and 36 without loss.

**Decision.** The Hessian between nodes has rows and columns for the quality factors
wherever the model attenuates, on the CPU and on a device with the CPU's bits, and an
elastic block or the speeds' part of one keeps every bit it had. Weigh a lossy block's
entries in the inversion's units, not by its Gauss–Newton diagonal, wherever a node lies
on the surface of water. Not done: a card's run of the new kernels (since done,
2026-12-23), and what a product or
a column for $Q$ costs beside an elastic one.

**Reproduce.** `cargo test --release --lib the_block_in_a_medium_that_attenuates` (the
library's test), `cargo test --release --test physics
the_hessian_between_nodes_is_the_products` (both physics tests; `verification/identities`
records `hessian_block_with_q` and `hessian_block_for_q`), and `cargo test --release --lib
cuda::tests::the_hessian_between_nodes` (the kernels on the host; with PoCL,
`OCL_ICD_VENDORS=<dir> VIBE_RATIONS_OPENCL_REQUIRED=1 … an_opencl_device_makes_the_solvers_hessian_between_nodes`).

## 2026-12-21 — Error bars with denser lines of shots: LOH.1 and Gullfaks

**Question.** The posteriors on LOH.1 (2026-12-02: 16 shots 500 m apart) and Gullfaks
(2026-12-04: 5 shots 2 km apart) took the surveys as built. How far do the error bars shrink
with a denser line over the same span? Data alone would give the square root of the ratio of
shots. And does the approximation still hold at the same cap?

**Method.** LOH.1: `loh1_shots::loh1_denser_shots` (`studies/hessian_study/loh1_shots.rs`,
`loh1_posterior`'s true-model case with `LOH1_SHOTS` shots, 31 by default, kept out of
`loh1_posterior.rs` so that the report's `hessian/posterior-loh1` stays current). 31 shots
250 m apart over the same 7.5 km; the same 76 receivers, prior, noise levels and cap of 768
products. On noether's CPU with six threads: 768 products in 27,423 s, 35.7 s each. Gullfaks:
`section_posterior`'s windows at 750, 1500 and 2250 m with the 1 km halo and 384 products.
The configuration is the maintainer's, with its five sources replaced by seventeen copies of
the first, 500 m apart from x = 1000 to 9000 m. The 1500 m window ran on gauss's GTX 1080
(four streams), 750 m on gauss's CPU (ten threads) and 2250 m on noether's CPU (six threads).
The comparison is the report's `hessian/posterior-gullfaks`, five shots at 384 products.

**Results.** LOH.1, error bars over the prior's at 30% noise, 31 shots | 16 shots
($\sqrt{16/31} = 0.72$):

| depth | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|
| 250 m | 0.045 \| 0.056 | 0.017 \| 0.022 | 0.045 \| 0.061 |
| 750 m | 0.063 \| 0.080 | 0.028 \| 0.036 | 0.127 \| 0.165 |
| 1500 m | 0.275 \| 0.312 | 0.125 \| 0.144 | 0.335 \| 0.395 |
| 2500 m | 0.532 \| 0.589 | 0.424 \| 0.468 | 0.497 \| 0.565 |

- Down to 1 km the error bars shrink to 0.73–0.83 of the 16-shot ones, near the square
  root. From 1.5 km down, where the prior rules, they shrink only to 0.85–0.94. The median
  ratio over depth is 0.88, 0.87 and 0.85 for $v_p$, $v_s$ and $\rho$ at 30%, and 0.88,
  0.85 and 0.89 at 100%.
- Deep blobs come back further at 100% noise: $\rho$ at 2 km 0.40 against 0.29, $v_p$ at
  2.5 km 0.47 against 0.38, $v_s$ 0.61 against 0.53. Above 1 km both lines return
  0.95–1.00, except $\rho$ at 1 km (0.83 against 0.75).
- The cross-talk stays: $v_p$–$v_s$ +0.65 at 1.25 km, $v_p$–$\rho$ −0.42 to −0.47 from 1.5
  to 2.5 km at 30%. The 16-shot run had +0.60 and −0.33 to −0.43.
- The dof rise by 15% at 100% (272 against 238) and 8% at 30% (388 against 358). Both runs
  stop at the cap, and the left-out bound is twice the 16-shot run's at every level (272
  against 139 at 100%, 3,021 against 1,543 at 30%).

Gullfaks, the window's mean error bar over the prior's, 17 shots | 5 shots
($\sqrt{5/17} = 0.54$):

| window | noise | $v_p$ | $v_s$ | $\rho$ | dof | left out |
|---|---|---|---|---|---|---|
| 750 m | 100% | 0.080 \| 0.122 | 0.114 \| 0.196 | 0.553 \| 0.695 | 138 \| 105 | 82 \| 19 |
| | 30% | 0.036 \| 0.057 | 0.054 \| 0.095 | 0.240 \| 0.390 | 184 \| 155 | 911 \| 216 |
| 1500 m | 100% | 0.110 \| 0.166 | 0.345 \| 0.584 | 0.835 \| 0.922 | 161 \| 121 | 74 \| 17 |
| | 30% | 0.054 \| 0.082 | 0.196 \| 0.350 | 0.523 \| 0.721 | 219 \| 182 | 827 \| 193 |
| 2250 m | 100% | 0.255 \| 0.325 | 0.528 \| 0.695 | 0.534 \| 0.716 | 109 \| 80 | 12 \| 3 |
| | 30% | 0.161 \| 0.216 | 0.296 \| 0.433 | 0.252 \| 0.403 | 156 \| 128 | 130 \| 37 |

- The error bars shrink to 0.55–0.91 of the five-shot ones. $v_s$ comes nearest the square
  root (0.55–0.76), $v_p$ next (0.64–0.79), and $\rho$ least (0.56–0.91). The 0.91 is
  $\rho$ at 1500 m and 100%, where it was already 0.92 of the prior's.
- The dof rise by 8–37%, more at higher noise. But the left-out bound grows 3.6–4.3 times.
  It passes the dof at every level down to 10% noise, and at 30% too at 750 and 1500 m.
- Cost: a product of 17 shots took 151.9 s on the card, 91.5 s on gauss's ten threads and
  200.1 s on noether's six. On this section the card is slower per shot (8.9 s) than gauss's
  CPU (5.4 s; the five-shot runs 5.7–6.3 s). LOH.1's coarser grid was 15.3 s a product of
  16 shots on the same card.

**Decision.** A denser line shrinks the error bars near the square-root rule where the data
rule ($v_s$, shallow) and far less where the prior rules. The cross-talk under LOH.1's
interface stays. A denser survey needs a larger cap: the left-out bound grows with the
shots, so at the same cap its dof are looser lower bounds. Read these at 100% noise, as the
earlier entries say. Nothing changes in the report, whose sections take the surveys as
built. Gullfaks's 2D sections go on a CPU, not a card.

**Reproduce:** `cargo test --release --test hessian_study loh1_denser_shots -- --ignored
--nocapture` (7.6 h on noether's six threads). Gullfaks: with the 17-shot configuration,
`GULLFAKS_CONFIG=<it> SECTION_HALOS=1000
VIBE_RATIONS_REPORT_RAW=out/section-posterior-dense just section-posterior gullfaks_1500`,
and likewise `gullfaks_750` and `gullfaks_2250` (10–21 h each on a CPU).

## 2026-12-22 — Ocean-bottom receiver gathers by reciprocity

**Question.** Paper 3 inverts ocean-bottom data: an OBS line records thousands of airgun
shots at tens of seismometers, delivered as receiver gathers (a SEG-Y file an OBS and
component, a trace a shot), as JAMSTEC's database and the group's Japan Trench line
[@kakhkhorov2024] have them. An inversion steps a run a shot and needs the same receivers
for every shot, so each OBS must become a source and every airgun shot a receiver of
pressure [@aki2002, §2.3]. How exactly does the solver's discrete scheme keep reciprocity
for the two pairs a gather needs (a hydrophone's pressure against an explosion, a
geophone's velocity against a force), where must the OBS sit for it to hold, and can a
reader take a gather through SEG-Y to an inversion's shot without losing it?

**Method.** In the solver's conventions (z down, $p = -\operatorname{tr}\sigma/3$), with
the airgun an explosion of moment rate $w$ at $A$ and the OBS at $B$: the hydrophone's
$p_B = (K_B/K_A)\, p_A$ of an explosion $w$ at $B$, and a geophone's $v_i(B) = -p_A/K_A$ of
a force $w$ along $i$ at $B$. Pairs of 2D runs on 201 × 81 nodes at 10 m (and 401 × 161 at
5 m), water ($v_p$ 1500 m/s, $\rho$ 1030) to 300 m over rock (2500, 1200, 2100), a free
surface, 1.2 s: the airgun at $x$ = 600 m, 10 m (or 100 m) deep, the OBS at $x$ = 1400 m,
5 m above the seabed between nodes (295 m) or 20 m into the rock on a node (320 m). The
velocities a run records at sample $m$ are of time $(m + \tfrac12)\Delta t$, the pressure of
$(m + 1)\Delta t$ (the stresses'), so the geophone's pair is compared after an exact shift
of half a sample (by FFT), over the first 0.8 of the record. Then end to end
(`receiver_gathers_become_the_reciprocal_runs_shots`): five airgun shots run the field's
way round, recorded every 2 ms by an OBS 50 m above the seabed, written as two SEG-Y
gathers (positions in centimetres along a line at an angle on the map, shuffled), read by
`vibe-rations gathers`'s code and resampled to the reciprocal run's 0.5 ms steps, against
that run.

**Results.** *The pairs in the scheme.* The geophone's holds wherever the OBS is: within
$1.2$–$1.5 \times 10^{-5}$ of the peak at 295 m on 10 m (with and without the time-dispersion
transform, the airgun at 10 or 100 m), $2.6 \times 10^{-5}$ on 5 m, $3.4 \times 10^{-5}$ at
320 m. (A first comparison that aligned the half step by averaging two samples gave
$3.1 \times 10^{-3}$ and $4.2 \times 10^{-4}$, falling with the step: the averaging's error,
not the scheme's.) The hydrophone's holds where the bulk modulus is the same over the nodes
each explosion spreads over: at 320 m on a node the best scale is 3.9236, $K_B/K_A$ of rock
over water to five figures, and the traces agree to $1.1 \times 10^{-6}$; at 295 m between
nodes the best scale is 0.676 and the traces still differ by 11.6% of the peak, as the
explosion at $B$ spreads over water and rock (the seabed's nodes cell-averaged). *End to
end*, first 5% for the farthest shot: its arrival came at 0.95 s of a 1 s record and the
field's record ended there too, so the interpolation's kernel was cut short over the last
16 samples; field records that run on past the run's, as a field's do, ended that. Then the
traces agreed to $3.4 \times 10^{-5}$ (hydrophone) and $2.7 \times 10^{-5}$ (geophone), at a
scale of 1.00002 for every trace: the resampling's ripple. A sinc under a Hann window
reaching 16 samples changes a 10 Hz Ricker taken from 2 ms to 0.5 ms by $-3.5 \times
10^{-5}$ in amplitude, the window's sidelobes reaching the pass band; under a Kaiser window
the change is $3.2 \times 10^{-5}$ at $\beta = 8$, $3.1 \times 10^{-6}$ at 10, $7 \times
10^{-8}$ at 12 and $-6 \times 10^{-8}$ at 14, the pass band narrowing from about 0.8 to 0.72
of the cut-off. With $\beta = 12$ and each output divided by its weights' sum (a constant
then passes exactly) the end-to-end traces agree to $1.6 \times 10^{-6}$ and $2.8 \times
10^{-6}$ of the peak. With the time-dispersion transform on they agree to $2.5$–$5.2 \times
10^{-4}$ for the four shots arriving before 0.8 s and 5–10% for the one at 0.95 s: in 2D the
un-warp spreads a record's cut end over it [@koene2018], and the two runs end at different
times.

**Decision.** `vibe-rations gathers` (`src/gathers.rs`, on `src/segy.rs`) turns receiver
gathers into shots this way: a hydrophone's gather an explosion at its OBS, a vertical
geophone's a force down, a radial one's a force along the line, every airgun shot a receiver
of pressure, the constants and the airgun's signature left to each source's wavelet. Points
go on the line by their geodesic distances on WGS 84 [@vincenty1975]; traces are sampled at
the run's times with the Kaiser window at $\beta = 12$. It warns when a hydrophone's OBS lies
between nodes: give it a node in the water. Not done, and needed before field data:
`live.npy` marks the shots a gather lacks or has dead, but the misfit doesn't read it, so
L2 would fit zeros there; a source that is pressure's own transpose (a volume injection)
would let a hydrophone sit on the seabed; the wavelet is still a Ricker or a Gaussian, not
estimated from the data; and an inversion holds every shot's observed traces, 10.5 GiB for
75 OBS of 2,500 shots, 60 s at 4 ms.

**Reproduce.** `cargo test --release --test physics receiver_gathers -- --nocapture` (the
end to end, 10 s), `cargo test --release --lib gathers` (the geodesic against Vincenty's
Flinders Peak–Buninyong line, places along and across a line, coordinate units, the
interpolator), `cargo test --release --test cli gathers` (the command). The pairs: run
the configuration above with an explosion at the airgun recording `vz` and `p` at the OBS,
then a force down and an explosion at the OBS recording `p` at the airgun.

## 2026-12-22 — GO_3D_OBS: an ocean-bottom line to stand in for field data

**Question.** Until the Japan Trench data come, can GO_3D_OBS [@gorszczyk2021] stand in for
them, and what does a 2D ocean-bottom line through it cost the solver?

**Method.** Its 2D samples (five inlines 25 km apart of $v_p$, $v_s$, $\rho$, $Q_p$ and $Q_s$,
Seismic Unix files, 842 MB, their SHA-256 the authors' own) read by `extrude`, which now
takes Seismic Unix files and the quality factors. The central inline (2001, $y = 50$ km),
175 km along dip and 30 km deep at 25 m, averaged onto 50 m nodes and kept at 25 m. A line
the field's way turned round: 29 OBS 6 km apart, as on the Japan Trench line
[@kakhkhorov2024], each an explosion on the last node of water above the seabed, and 856
airgun shots 200 m apart, 10 m down (our assumption), as receivers of pressure; a Ricker of
0.8 Hz (1.6 Hz at 25 m), 60 s, the time error removed, the bottom layer's $\alpha$ at
5 Hz; at 50 m the time step (2.6 ms), the layers' speed and the operator's band pinned alike
in the true model and the start, so their traces share their sampling. Sized with `plan` and `memory --invert`; one OBS, over the trench under 7.9 km of
water, run for 60 s at 50 m with $Q$ on four cloud cores.

**Results.** *Averaging*: the first 50 m extrusion was refused, a node at the seabed coming
out at $v_p$ 1581 m/s and $v_s$ 1369 m/s, a negative $\lambda$. The seabed is hard ($v_s/v_p$
0.43 in the rock under the water): with a third of its cell water, the water's compliance
lowers the node's P modulus while its S modulus is the rock's alone. 25 of the inline's
2.1 M nodes are so; they now take the rock's averages alone, and only they, so Marmousi2's
soft seabed and its files are unchanged. $1/Q$ is averaged with the compliances as weights,
the loss of the harmonic mean of the complex moduli to first order and the solver's rule at
an interface. No sample of GO_3D_OBS lets its bulk modulus amplify (the least margin
$1/Q_p - \frac43 (v_s/v_p)^2/Q_s$ is $1.7 \times 10^{-3}$), but 1537 averaged nodes did,
the water's $Q$ of 10000 diluting a seabed node's P loss while its S loss is the rock's;
their $1/Q_p$ is raised to the shear part. At 50 m $v_s$ runs from 474 m/s, $Q_s$ from 11.5;
at 25 m from 445 m/s and 10.8. *Cost*, 29 shots and 856 receivers, 60 s:

| Grid | Highest frequency | $Q$ | Steps | Cell updates a run | Gradient, CPU | Gradient, GPU | `invert` | `invert --gpu` |
|---|---|---|---|---|---|---|---|---|
| 50 m | 2.0 Hz | no | 23,077 | $4.9 \times 10^{10}$ | 2.5 GiB rebuilt | 0.75 GiB rebuilt | 5.1 GiB | 7.1 GiB |
| 50 m | 2.0 Hz | yes | 23,077 | $4.9 \times 10^{10}$ | 23 GiB | 12 GiB | 26 GiB | 12 GiB |
| 25 m | 4.0 Hz | no | 45,172 | $3.8 \times 10^{11}$ | 9.2 GiB rebuilt | 2.5 GiB rebuilt | 15 GiB | 37 GiB |
| 25 m | 4.0 Hz | yes | 45,305 | $3.8 \times 10^{11}$ | 126 GiB | 65 GiB | 133 GiB | 65 GiB |

The gradients' memory is the true model's, the inversions' at 50 m `line.toml`'s smoothed
start's (a few percent apart). With the time error kept (the earlier sizing's layered
stand-in) a run took 2.7 times the steps. *The run*, before the time step was pinned
(2.66 ms, 22,566 steps): 571 s at 83 Mcell/s; the peak $|v|$ fell from $2.9 \times 10^{-4}$ m/s at
5 s to $1.4 \times 10^{-5}$ at 58 s, with nothing growing in the layers.

**Decision.** `just go-3d-obs` fetches and converts it (`examples/go_3d_obs/`, the data and
model files git-ignored: CC BY-NC-SA 4.0); `line-true.toml` makes the stand-in's data,
`line.toml` inverts them for $v_p$ and $v_s$ with $Q$ held; `elastic-true.toml` and
`elastic.toml` are the same without $Q$. At 50 m an elastic stand-in fits the GTX 1080s
(7.1 GiB replayed, 0.75 rebuilt); one with $Q$ fits only gauss's memory, on its CPU. The
elastic stand-in goes first, on the cards, the run with $Q$ after (the coordinator's pick,
22 Dec). Not chosen yet: the start (smoothed over 2 km, $v_s$ under the seabed starts at
1116 m/s against 474, so the slow sediments' waves will skip cycles), mutes, stages, the
misfit, and holding the water's $v_p$ below a seabed that isn't flat (`fixed_above` is a
depth).

**Reproduce.** `just go-3d-obs` (about 3 minutes after the download), then `vibe-rations
plan` and `vibe-rations memory --invert` on the two configurations; the 25 m rows with
`points = [7001, 1, 1201]`, `spacing = 25.0`, `pml_width = 40`, 25m/'s files and a 1.6 Hz
Ricker, the elastic rows without `qp` and `qs`. The run: `line-true.toml` with the OBS at
123 km alone.

## 2026-12-22 — The line search's first trial as the gradient run

**Question.** An iteration of an inversion is a line search and the gradient where it ends.
Each trial of the search is a forward run per shot, and the gradient run at the step taken
steps those forward runs again before it goes back. "Inversions on a GPU" (2026-11-28) left
the lead: made as a gradient run at once, a first trial that is taken needs no second forward
pass, 14% of an iteration on the card there and 18% on the CPU, at the same bits. A first
trial that isn't taken then costs a gradient run where a forward run would have done. When
is the first trial taken, and what does the change save?

**Method.** `Inversion::iterate` can make a search's first trial as the gradient run and
keep its model, gradient and illumination: if the search ends at that trial they are the
iteration's, else they are dropped before the next trial's forward run. A gradient run's
misfit is its forward run's (`Misfit::value` is the first half of `evaluate`), so nothing
else changes. Counted on 28 inversions from the command line, of four small surveys: a
sphere to find in 3D (40 × 36 × 30 nodes, two shots), the same in 2D, and each with $Q$;
rebuilt and replayed, with the plain loops, spread over a worker process, with each of the
six misfits, two stages with mutes, Hessian probes, steepest descent with one pair, and the
quality factors as unknowns, nine of them for 5 to 12 iterations. Each was run by main's
build and by the new one, their files compared byte for byte and their `inversion.json`
iteration by iteration. The work is its `forward_runs`: the runs counted as they happen, a
gradient as 4.75 forward runs replayed and 5.51 rebuilt (`speed::gradient_runs`).

**Results.** By the step a search tries first (the trial counts are the same in both
builds):

| the step tried first | searches | took the first trial |
|---|---|---|
| a stage's first, the gradient scaled to `initial_step` | 31 | 8 |
| one scaled by L-BFGS's pairs | 68 | 66 |
| of those, the one after a stage's shortened first step | 16 | 16 |

These are not 99 independent searches: the two scaled steps that were shortened are one 2D
inversion's sixth iteration, run alone and with a worker. With a gradient at $g$ forward
runs, a first trial made as the gradient run saves one forward run where it is taken and
costs $g - 1$ more where it isn't, so it pays where more than $1 - 1/g$ of first trials are
taken: 79% replayed, 82% rebuilt or on a card. A stage's first step is far under that, a
scaled step far over. So the rule: a guess is tried with a forward run, as before, and a
step the pairs scaled with the gradient run, unless the last such step was shortened, and
then with a forward run until one is taken whole again. With it 66 first trials were
gradient runs, 64 of them taken. Every model file is main's byte for byte, and every
iteration's misfit, step, trial count and largest change the same. The work in forward runs:

| inversions | main | now | |
|---|---|---|---|
| all 28 | 1625.0 | 1513.5 | −6.9% |
| 3D, 6 iterations, rebuilt | 91.14 | 81.14 | −11.0% |
| 3D, 5 iterations, replayed | 69.00 | 61.00 | −11.6% |
| 2D with $Q$, 8 iterations, every first trial taken | 101.50 | 87.50 | −13.8% |
| 2D, three stages of 4 iterations | 199.30 | 181.30 | −9.0% |
| 2D, 10 iterations, the sixth's step shortened | 143.22 | 138.24 | −3.5% |
| 3D, 2 iterations | 39.06 | 37.06 | −5.1% |
| one iteration, or two stages of one | | | 0 |

With every scaled step taken whole the saving tends to $1/(1 + g)$ of an iteration: 17.4%
replayed, 15.4% rebuilt, 15.3% on a card. The 2D inversion of 10 iterations shows the other
side: seven rounds of forward runs saved, and one gradient run's way back spent on the step
that was shortened, which takes back 4.5 of them.

On the clock (four cloud cores, the six-iteration 3D inversion five times by each build in
turn) its runs took 41.2–45.3 s with main's build (median 41.4) and 35.2–39.1 s with the
rule (median 37.6): 9% less by the medians and 15% by the quickest, round the 11% counted.
A build with the update loops' one pass per derivative and without the rule took 41.5–45.2
s, so on a grid this small the gain is the search's alone.

A rule written first, the gradient run only after a search that took its first trial, saved
16 rounds of forward runs fewer on the same inversions (1545.5 forward runs in all): it
held back after each stage's shortened first step, the table's last row.

The gradient run is now made inside the search, which holds its direction, the trial and
which unknowns a bound holds, 17 bytes an unknown, where the gradient run after a step held
the step alone, 8. So an inversion's memory peaks 9 bytes an unknown higher, 220 kB of
69.5 MB on the 3D survey, which the plan counts, exactly.

**Decision.** In, as that rule, with no setting: the results are the same bits, and a
search that would lose by it stops trying after one loss. A truncated Newton iteration
(`newton_iterate`) still searches with forward runs: its steps weren't counted. The planner
(`web/src/settings.rs`) now counts an iteration as a gradient per shot, with one trial's
forward run per shot where the step is a guess, which the plan counts (`guessed_steps`: each
stage's first, and every iteration with `memory = 0`); the times its tests hold (40 minutes
in the dev container, 5631 s, 622.8 s and 491.4 s on a GTX 1080, 10.96–11.01 s for the
sphere inversion) were measured with a forward run for every trial and are held against the
count as it was. Not measured: a card. By the count the 30 iterations on Marmousi2's central
part (2026-11-28: 1 h 34 min on gauss's GTX 1080, every first trial taken) would do 13–16%
less work.

**What the studies' own counts of work now mean.** Three studies count L-BFGS's work
themselves, a forward run a shot for each trial and a gradient run a shot for each
iteration, which is what an iteration was: `studies/hessian_disk.rs`,
`studies/hessian_study/disk_probe.rs` and `studies/hessian_study/transmission.rs`. Their
iterations are `Inversion::iterate`'s, so each first trial taken as the gradient run is now
counted as a forward run that is no longer made. What they write is what they wrote, since
the trial counts, misfits and models are the same, and a budget of work ends on the same
iteration. Where L-BFGS is set against Newton's steps at the same work ("What the Hessian
adds: a disk seen from every side or from the top", 2026-12-01, and "Newton's steps after
L-BFGS's on the disk", 2026-12-11) the count now errs against L-BFGS, by up to
$1/(1 + g)$ of its work, and L-BFGS came out ahead in both; the transmission study's
surveys are all inverted by L-BFGS and counted alike. The files are left as they are: the
report's disk experiments depend on them, days of runs, for a count that moves no
conclusion. A study written from now on should take the inversion's own count
(`Inversion::speed`'s `forward_runs`).

**Reproduce.** `cargo test --release --lib inversion::tests::a_first_trial_as_the_gradient_run`
(three inversions over seven iterations: the same bits, and each one's runs as counted);
`--lib memory::tests::counts_what_an_inversion_allocates`; and `vibe-rations invert` on any
configuration with a few iterations, whose `inversion.json` has each iteration's `trials`
and the runs' `forward_runs`.

## 2026-12-22 — A row's derivative in one pass

**Question.** A derivative along a row adds the stencil's $L$ pairs of values, each times its
coefficient. `Stencil::forward` and `backward` did it a term at a time: a pass over the row
for the nearest pair, then one for each pair outwards, each reading the scratch row's sum and
writing it back. Each half of a step takes nine such derivatives a node. Would one pass,
with a value's sum kept in a register until all its terms are in, be faster at the same
bits?

**Method.** `fd::weighted_differences::<A, L>` is that pass, compiled for each half-length
$L$ from 1 to 8 (the stencil dispatches on its own), so the terms unroll and the loop over
the row vectorises as it did. A value's terms are added in the order they were: the nearest
pair's product first, then each pair outwards added to the sum, the product rounded and then
the sum, or fused into it, as the loops' arithmetic says (`simd::Arithmetic`). A unit test
holds the one pass against a pass a term at orders 2 to 16, with Taylor and optimised
coefficients, three strides and both arithmetics, on rough values, so that a sum taken in
another order would round differently. The kernels a GPU runs already added the terms a node
at a time in that order, so they are untouched.

Speeds were measured on four cloud cores (a Xeon at 2.3 GHz with AVX2), a machine shared
with others, whose speed swings by 20–30% from one half minute to the next. So the builds
were stepped in turn inside one process. A small program depends on two checkouts of the
library under two names (main's and the new one's, their package versions made to differ so
that one lock file holds both), sets up `examples/layered.toml` (129 × 129 × 81 nodes) at
the order asked for in each, steps both until no subnormal value is left on the grid (300
steps; the next entry says why that matters), and then steps them in turn, five steps of
each (`Solver::step_velocity_with` and `step_stress_with`, timed apart), for 30 to 60
rounds. A round's batches lie within a second of each other, so the machine's swings fall on
both, and the measure is the median over the rounds of the new build's time over main's in
the same round. A third build was stepped in the same rounds, as a check of the measure: the
branch's head nineteen commits on, with the next entry's option, whose loops are the same.

**Results.** The new loops' time for a step over main's (the two halves of a step alike to
within 0.02, except at order 4, whose velocity half takes 5–6% less and stress half 2%):

| order | 4 | 8 | 12 | 16 |
|---|---|---|---|---|
| four threads | 0.96 | 0.93 | 0.91 | 0.95 |
| one thread | 0.97 | 0.93 | 0.89 | 0.97 |

So a step takes 7% less time at the default's order 8, 3–4% less at order 4, 9–11% less at
order 12 and 3–5% less at order 16, on one thread and on four alike. (Measured again with
ten times the rounds, two entries down: about 5% at order 8, 3–7% by the run.) The two
builds of the new loops came out within 0.01 of each other in all eight cases, which is the
measure's own scatter. Why order 12 gains most and order 16 least wasn't looked into here;
why order 16 gains least is found two entries down.

**The commit's message says more, and is wrong.** It has order 8 at 7% on four threads and
23–25% on one, and the other orders at 10–40% (2a5b756). Those figures came from whole
programs run one after the other, each taking the quickest of several batches of its own
steps, and on this machine two such runs of one build differ by more than the effect: main's
own one-thread speed at order 4 came out at 36.9 and at 47.3 Mcell/s five minutes apart, the
new loops' at 27.5 and 38.9, which read alone would have the new loops a fifth slower.
Stepped in turn, one thread gains what four do. **To compare two builds on a shared
machine, step both inside one process, a few steps of each in turn.**

Every output file is main's: 148 runs, gradients and inversions from the command line, with
and without a free surface, water, $Q$, in 2D, at orders 2 to 16, rebuilt and replayed, write
the same 1,436 files byte for byte, and the 56 physics tests print main's misfits to the
last digit.

**Decision.** In: the same bits, less work a value, and 3–11% less time a step. Not measured
on gauss, noether or the Mac: the loop is the same source for every instruction set, so the
Mac's NEON copy and the browser's SIMD128 one are compiled from it too.

**Reproduce.** `cargo test --release --lib fd::tests::a_row_in_one_pass` for the bits. For
the speed, a crate outside the repository, since it needs two checkouts: in its `Cargo.toml`
`vr_base = { package = "vibe-rations", path = "<main's checkout>", default-features = false }`
and `vr_head = { …, path = "<the new one>" }` (give one checkout another `version`), rayon,
and the repository's release profile (`lto = "thin"`, `codegen-units = 1`); in its `main.rs`
a `Simulation` of each from the same configuration, stepped as described above.

## 2026-12-22 — Subnormal numbers ahead of the first arrivals

**Question.** Timing the loops for the entry above, a whole run came out far slower than its
steps once the wave has filled the grid: `examples/explosion.toml`'s 534 steps go at 67–83
Mcell/s by its `run.json`, on a machine that steps `examples/layered.toml` at 90–115 once
its wave has filled the grid. Where does the start of a run lose the time, and can it be
had back?

**Method.** Four measurements, all on four cloud cores (a Xeon at 2.3 GHz).

1. *Counting.* A throwaway test stepped `examples/layered.toml` and counted, after every
   step, the values of the nine fields that are subnormal (`f32::is_subnormal`: nonzero and
   below $1.18 \times 10^{-38}$, the smallest number with full precision), and timed the
   steps 25 at a time.
2. *What one costs.* A C loop, `a[i] = b[i]*c + d[i]*e` over 4,096 values, timed with
   ordinary operands and with operands of $10^{-39}$, compiled with and without AVX2.
3. *Flushing.* An x86-64 CPU's control register (MXCSR) has two flags for this:
   flush-to-zero, which writes zero where a result would be subnormal, and
   denormals-are-zero, which reads a subnormal operand as zero. First they were set from
   outside, by a three-line library preloaded into the unchanged program
   (`LD_PRELOAD`: its constructor sets them on the main thread, and Linux starts a thread
   with its parent's), then by the option below, which writes the same files. Runs with and
   without were made in turn, since the machine's speed drifts.
4. *How far apart.* The traces of the same run with subnormal numbers kept and flushed.

**Results.** *Where they are.* A source's field reaches a node long before its wave does:
at order 8 each step carries a value's influence seven nodes further along each axis (two
half steps of three and a half), weighted by the stencil's outermost coefficients, so ahead
of the wavefront lies a precursor that falls by orders of magnitude from each node to the
next, through the subnormal numbers and on to zero. In the layered example (1,666 steps):

| after step | 4 | 12 | 27 | 54 | 81 | 108 | 135 | 162 | 189 | 216 |
|---|---|---|---|---|---|---|---|---|---|---|
| subnormal values, % of all | 0.01 | 1.4 | 3.1 | 4.4 | 3.2 | 1.8 | 0.7 | 0.2 | 0.03 | 0 |

The shell of them grows until it reaches the grid's edges and is gone by step 216, when
every node that will ever move holds an ordinary number (17% of the values stay exactly
zero, most of them the arrays' padding). Over the run they are 0.22% of the values.

*What one costs.* The loop takes 0.4–0.9 ns a value with ordinary operands and 66–87 ns
with subnormal ones, 100 to 170 times as long, with AVX2 or without: Intel's CPUs leave
such an operation to microcode. With the flags set it takes 0.4–0.7 ns again. So 0.22% of
the values can cost a tenth to a third of a run's time, and where they are concentrated a
step takes three to four times as long. The layered example's steps, timed 25 at a time,
kept and flushed in turn, twice each (milliseconds a step, and the share of the values that
are subnormal as a batch ends):

| steps | 1–25 | 26–50 | 51–75 | 76–100 | 101–125 | 126–150 | 151–175 | 176–200 | 201–450 |
|---|---|---|---|---|---|---|---|---|---|
| subnormal, % | 2.9 | 4.5 | 3.6 | 2.2 | 1.0 | 0.4 | 0.1 | 0.01 | 0 |
| kept, ms | 31–33 | 49–50 | 53–56 | 45–46 | 30–31 | 19–22 | 16–17 | 13–15 | 12–20 |
| flushed, ms | 23 | 16 | 18 | 16–18 | 13–18 | 12–13 | 13–14 | 12–13 | 11–21 |

The first 200 steps take 6.4–6.7 s kept and 3.1–3.3 s flushed. (Why the first 25 are slow
flushed too wasn't looked into.)

*What flushing gains.* Whole runs kept and flushed, in turn, by the option below (seconds of
stepping, from each run's own record):

| | pairs | kept, s | flushed, s | less time: median (range) |
|---|---|---|---|---|
| `examples/explosion.toml`, a run: 101 × 101 × 67 nodes, 534 steps | 15 | 4.4–6.2 | 3.1–5.0 | 21% (9–33%) |
| `examples/layered.toml`, a run: 129 × 129 × 81 nodes, 1,666 steps | 5 | 31.2–36.2 | 25.6–32.4 | 11% (3–18%) |
| an inversion of 81 runs on 40 × 36 × 30 nodes | 3 | 47.1–57.0 | 43.4–49.3 | 13% (6–14%) |
| the layered example's gradient, rebuilt backwards | 2 | 133.2 | 121.7, 123.4 | 7%, 9% |

The rebuilt gradient's pairs are one kept run between two flushed ones. The same gradient
replayed from checkpoints was paired only with the preloaded library: 137.3 against 118.0 s
and 134.3 against 111.5 s, 14% and 17% less (the option's own runs of it, eight minutes
apart, took 137.9 and 105.3 s). The library's other pairs, earlier the same day: the
explosion's run 21–30% less in four, the layered one's 3–17% in four, the inversion 1–7% in
three. The machine's own speed moves by a tenth or more between the two runs of a pair,
hence the ranges.

The gain is the share of a run spent with the shell on the grid, so it is largest for a
short run on a grid of some size and smallest on a small grid, which the precursor crosses
in a few steps. A gradient run meets the shell three times, in its forward pass, in the
adjoint pass, whose field starts from nothing too, and going back through the forward run's
first steps.

*How far apart.* Flushed, a run is no longer the default's bits. The differences of the
traces, as a share of each component's peak: $2 \times 10^{-21}$ after the 50 steps of a 2D
run whose far receivers record only precursors (the command line's test), $2.7$–$2.9
\times 10^{-7}$ after the explosion example's 534 steps, $1.7$–$3.0 \times 10^{-5}$ after
the layered example's 1,666, which is what fused multiply-adds move them by (2026-11-28).
What is flushed is below $10^{-38}$, and the scheme is linear, so in exact arithmetic the
two runs would stay that far apart. In single precision a change of any size sooner or
later moves how some sum rounds at a larger value, the two runs then differ by a unit in
that value's last place, and from there they collect round-off apart. So between the same
bits and round-off apart there is nothing: no small perturbation stays small. The layered
example's gradient run has a misfit of 1.548943e-2 kept and 1.548929e-2 flushed.

*What it is, formally.* Rust's compiler assumes the flags are as a program starts with
them. The standard library's documentation of `_mm_setcsr` calls changing them immediate
undefined behaviour and deprecates the function for it, since whatever the compiler
evaluates itself it evaluates with subnormal numbers kept, and it may reason from that. In
practice that is where every C program stands that GCC links with `-ffast-math`, whose
start-up code sets the same two flags (GCC 13.3 here: MXCSR reads 0x9fc0 in such a program
and 0x1f80 otherwise); nothing went wrong in any run here, and the flushed runs' files by
the preloaded library and by the option are the same bytes. But it is not a position to put
every user in unasked.

**Decision.** An option of the program, off unless asked for: `vibe-rations
--flush-subnormals <command>` (`simd::flush_subnormals`; on an x86-64 CPU under Linux only,
refused in words elsewhere). It sets the flags on the main thread before anything is
computed and gives every thread of the pool the same to start with. The other threads the
program starts, a run server's and an inversion's own, flush because Linux starts a thread
with the flags of the one that started it, which a unit test holds; a system that starts
each with the default's would flush in some threads and not in others while the record said
flushed, so there the option is refused. A run, a gradient and an inversion then
say `"subnormals": "flushed"` in `run.json`, `gradient.json` and `inversion.json`; the
default writes what it wrote, byte for byte. It is refused where this process's CPU would
not do all the stepping, or must agree with others: with `--gpu` (a card keeps subnormal
numbers at no cost, and its results are the default's bits), with `--remote` and `remote`
(a run server flushes if it was itself started with the option), and with `--worker` and
`worker` (a spread inversion is one worker's bit for bit only while every worker computes
alike). Not the default, for three reasons: the default's results are the same bits from
every copy of the loops, on every machine and on a GPU, and this would end that for the
CPUs that flush; a browser's WebAssembly can't flush, and an ARM CPU isn't asked to; and
the compiler's assumption above. The tests, CI and the report's experiments run with
subnormal numbers kept: the option is the program's, so no test binary can be flushed by
its environment.

Left out: a flush in the update loops themselves, a value under a threshold written as
zero. The threshold would be in the fields' own units, which follow the source's size (the
test's 2D explosion has traces that peak at $6 \times 10^{-12}$ m/s), and the absorbing
layers' memory and the sponge decay through the same range, so every pass would need it;
and it would change the default's bits for every machine at once.

A consequence for measuring: **a short run's `mcells_per_second` is not the machine's
speed** on an Intel CPU. The explosion example's is two thirds to four fifths of what it is
flushed (67–83 Mcell/s against 88–120 in ten pairs). The planner's built-in profiles were
read off whole runs, so they include it; a comparison of two builds should time steps after
the grid has filled, as the entry above does.

Not done: a run server's list of its finished runs' speeds (`speeds.json`, `GET /api/info`)
doesn't say whether a run was flushed, so a server started once with the option and once
without mixes the two until five new runs of a kind have replaced the old; and the page's
Plan tab neither offers the option in the commands it writes nor times a run with it.

Not measured: gauss's and noether's CPUs (Intel's Haswell and Ivy Bridge, so most likely
alike), an AMD CPU, and ARM, where the option is refused and whether an M1 pays anything
for a subnormal number isn't known.

**Reproduce.** `vibe-rations run examples/explosion.toml --out a --quiet` and
`vibe-rations --flush-subnormals run examples/explosion.toml --out b --quiet`: the
`wall_seconds` of `a/run.json` and `b/run.json`, and the traces' difference. `cargo test
--release --test cli flushes` runs the 2D case whose far receivers record 365 subnormal
samples kept and none flushed, and `--lib simd::tests` what a thread, a pool's threads and
a thread started by one that flushes do with the flags.

## 2026-12-22 — The one pass at eight terms

**Question.** The one pass (two entries up) gained least at order 16, and that entry left
why. A review of the branch found it in the machine code. At eight terms a value's sum is
one loop over the row, as at the other lengths, but the two arrays of rows that loop reads,
which `std::array::from_fn` builds, are built by functions the compiler left out of line
(`core::array::try_from_fn`, one for the rows above and one for those below). So each of a
row's nine derivatives calls twice, eighteen calls for a row's update, and each call writes
eight slices to memory for the loop to read back. Can the pass be written so that no call is
left, at no cost to the other orders?

**Method.** Three things.

1. The pass in a crate of its own in twelve formulations (the three arrays from `from_fn`;
   filled by a loop over the terms; one array of a weight and two rows a term; the three
   arrays written out by the caller, term by term; and variants of each), compiled at 2, 7
   and 8 terms with AVX2, and the loop over the row read from the disassembly: the values an
   iteration takes and its instructions.
2. The same in the solver as built: the calls left in each update's block of rows
   (`solver::block_avx2`) and the loops between its backward branches, from `nm` and
   `objdump` on the release binary.
3. Times, as two entries up, with four builds stepped in turn in one process: main, the
   one-pass commit, the branch's head and the candidate, the builds' order turned round by
   round. Where a per cent mattered, 600 rounds on four threads and 300 on one. Each ratio
   is the median over the rounds of one build's time over another's in the same round, with
   a standard error from the rounds' quartiles, $1.2533\,(q_3 - q_1)/(1.349\sqrt n)$.

**Results.** What the compiler makes of the pass, by how its arrays are made:

| The arrays | Two terms: values an iteration | Eight terms |
|---|---|---|
| from `from_fn` (as committed) | 32 | the rows' two arrays built out of line, 18 calls a row |
| filled by a loop over the terms | 16 (a bounds check stays in the loop's head) | in line |
| one array of a weight and two rows | 32 | in line, 62 instructions an iteration |
| written out by the caller | 32 | in line, 40 instructions an iteration |

Written out, every length gets the shortest loop of the twelve. Timed, the committed loop
still wins everywhere but at order 16. A step's time over the committed loop's, on four
threads and on one:

| The pass | Order 4 | Order 8 | Order 12 | Order 16 |
|---|---|---|---|---|
| filled by a loop, at every length (40–120 rounds) | 1.01–1.02, 1.03 | 1.01, 1.00 | 1.02, 0.99 | 0.91, 0.92 |
| written out, at every length (80 rounds) | 1.04, 1.02 | 1.01, 1.03 | 1.02, 1.02 | 0.91, 0.91 |
| the same, 600 and 300 rounds | 1.003 ± 0.003, 1.005 ± 0.006 | 1.013 ± 0.004, 1.014 ± 0.006 | | |
| written out at eight terms alone | 0.999 ± 0.003, 1.000 ± 0.005 | 1.002 ± 0.004, 1.003 ± 0.005 | 1.004 ± 0.009, 0.999 ± 0.016 | 0.923 ± 0.007, 0.927 ± 0.008 |

(The first two rows are against the one-pass commit, whose pass is the head's, as the ratio
of the two builds' medians; the last two against the head in the same rounds, 100 and 60
rounds at orders 12 and 16.)

So the calls cost order 16 7–8% of a step, and written out at every length the pass costs
the default order 8 about 1%, though each of its loops is the committed build's or shorter.
What differs is around the loops: at two terms the loop is the same instructions and the
row's length is kept on the stack, and the velocities' kernel has 269 exits for a slice out
of bounds against 112. A row here is 129 values and its halo, four to nine iterations of
such a loop, so the code around a loop weighs about as much as the loop. That is as far as
it was traced.

Written out at eight terms alone, no call is left in the kernels, which are 7 to 12 KB
smaller (the velocities' 84 KB for 91), and the other seven lengths have the loops they had:
as many, and but for one as long to within an instruction. A step's time is then the
committed build's at orders 4, 8 and 12. Its halves are not: at order 4 the velocities'
half took 3.0 and 3.2% longer and the stresses' 1.7 and 1.6% less, on four threads and on
one, **for a change in an arm that order 4 never runs**. A kernel is one function holding
all eight lengths' loops for its nine derivatives, and the compiler places and allocates it
as a whole.

**One length's loops in a kernel.** Would a kernel compiled for one length be faster, then?
A probe with every arm but four terms' taken out, so that the compiler drops the others'
loops: 1.001 ± 0.005 of the committed loop's time at order 8 on four threads, 0.982 ± 0.005
on one. Not worth the kernels' types carrying the length.

**The one pass's own gain, again.** Each of these runs timed the one-pass commit against
main once more, most with more rounds than the entry two up had. Its time for a step over
main's, that entry's figure first, then the range over all runs, and the runs of 300 rounds
or more:

| Order | Four threads | One thread |
|---|---|---|
| 4 | 0.96; 0.96–0.99 of eight; 0.975 ± 0.004, 0.972 ± 0.004 | 0.97; 0.96–1.00 of eight; 0.990 ± 0.006, 0.961 ± 0.005 |
| 8 | 0.93; 0.93–0.96 of seven; 0.956 ± 0.004, 0.950 ± 0.005, 0.957 ± 0.004 | 0.93; 0.93–0.97 of seven; 0.968 ± 0.005, 0.942 ± 0.005 |
| 12 | 0.91; 0.88–0.91 of four | 0.89; 0.87–0.90 of four |
| 16 | 0.95; 0.95–0.98 of four | 0.97; 0.97 of four |

So the one pass takes about 5% off a step at order 8, 3–7% by the run, where that entry
said 7%; about 2% at order 4 (0–4%), 11% at order 12 (9–13%) and 3% at order 16 (2–5%). Its
table was one process's 30 to 60 rounds, and **a ratio moves more between processes than
its rounds say**: the same two builds at order 8 on one thread gave 0.968 ± 0.005 and
0.942 ± 0.005 an hour apart, and at order 4 0.990 ± 0.006 and 0.961 ± 0.005. Each process
lays its arrays out afresh, and the machine's other tenants change. Two builds stepped in
the same rounds are steadier: the head, which is the one-pass commit with a refactoring of
the stress update and the option of the entry above since, came out 0.992 to 1.009 of it in
six runs at order 8, and 0.995 to 1.018 in four at order 4.

With the eight-term arm written out, the branch's step over main's, from the runs of 600
and 300 rounds (100 and 60 at orders 12 and 16):

| Order | 4 | 8 | 12 | 16 |
|---|---|---|---|---|
| four threads | 0.983 ± 0.004 | 0.961 ± 0.004 | 0.897 ± 0.006 | 0.890 ± 0.008 |
| one thread | 0.985 ± 0.005 | 0.949 ± 0.005 | 0.880 ± 0.011 | 0.898 ± 0.007 |

**Decision.** The eight-term arm of `Stencil::differences` writes its three arrays out
(`fd::sum_of_terms` is the pass both forms share), and the other seven are left as they
were: order 16 takes 7–8% less time a step, 10–11% less than main's, and no other order's
step moved. Not written out at every length, though that is the tidier source and the
shorter loops. And no kernel for each length. For the method: the machine code says where
to look, and only a timing says what it is worth; for a per cent that is hundreds of rounds,
more than one process, and both halves of a step.

Not read or timed: the loops Apple silicon's NEON and the browser's SIMD128 get, whose
compilers may leave other things out of line, and gauss and noether.

**Reproduce.** `cargo test --release --lib fd::tests::a_row_in_one_pass` for the bits at
orders 2 to 16. For the calls, `nm -C target/release/vibe-rations | grep try_from_fn` (none
names `fd` now) and `objdump -d` of `vibe_rations::solver::block_avx2::<3,
vibe_rations::solver::VelocityUpdate>`. For the times, the crate of two entries up with four
checkouts in place of two. For the probe, leave `differences` its four-term arm alone and
time order 8.

## 2026-12-22 — A refused upload's connection, reset

**Question.** `tests/remote.rs`'s `an_upload_says_how_long_it_is`, new on this branch with
the rule it holds (an upload without a `Content-Length` is refused, 411), failed once in
another thread's run of the whole suite on four busy cores: its client's half-close said
"Transport endpoint is not connected" (`ENOTCONN`). It then passed five times alone and
three times in its binary. What makes a half-close fail, is the fault the test's or the
server's, and what is a real client told?

**Method.** (1) Read from tiny_http 0.12.0's `request.rs`, as vendored: a body with a
length is always read to its end before the connection moves on (up to 1 KiB before the
handler has the request, longer ones by `EqualReader` as the request is dropped), and a
body sent in chunks never is. So the guess: the server answers 411 from the request's head
and closes, the test's requests saying `Connection: close`, while the body is unread or
still on its way, and Linux resets a connection closed with data unread, or that data
reaches after its close. (2) To test the guess, the test's client written again as a
script that waits 0.3 s before its body and again before its half-close, 20 times each of
the test's four cases, against the server built each way: without the fix it should fail
every time in the two cases in chunks and in neither of the two without a body. (3) The
rate as it happens by itself: the test run 800 times beside 24 busy loops on the cloud
container's four cores. (4) The fix, `ReadOut` in `vendor/tiny_http/src/request.rs`: as a
request is dropped, what is left of a body in chunks is read to its end, 4 KiB at a time,
and nothing past it. Then the same runs again, and a new test,
`a_body_in_chunks_and_never_read_resets_nothing`, against the server built each way: its
client reads the refusal to the connection's end first, then sends 16 MiB in chunks of
64 KiB and half-closes; on a connection kept open, it sends its body after the refusal
and another request after that; and it sends all three at once. (5) Real clients against
both builds: Python 3's `http.client`, which sends a whole body before it reads anything
(as `requests` does), 1 and 16 MiB in chunks, 20 uploads of each; curl 8.5.0 with `-T` and
`Transfer-Encoding: chunked`, 64 MiB from a file and from a pipe, with the `Expect:
100-continue` it sends by itself and without it; and raw requests for a client that asks
`Expect: 100-continue`, is refused, sends no body and keeps the connection.

**Results.**

| | the body left unread (0.12.0) | the body read out |
|---|---|---|
| the test's client, waiting 0.3 s | `ENOTCONN` at the half-close in 40 of 40 uploads in chunks, in 0 of 40 without a body | in 0 of 80 |
| the test beside 24 busy loops | 4 of 800 runs fail, each with `ENOTCONN` at the half-close | 0 of 2,400 |
| the new test: the refusal read, then 16 MiB sent | a broken pipe after 1, 1, 1, 28 and 58 chunks (5 of 5 runs) | sent whole; 0 of 800 runs fail beside the busy loops |
| the new test: another request on the same connection | 400, the body sent after the refusal or with it (3 of 3 runs each) | 200 |
| `http.client`, 16 MiB in chunks | `BrokenPipeError`, 20 of 20 | the 411 and its reason, 20 of 20 |
| `http.client`, 1 MiB in chunks | `BrokenPipeError` 19 of 20, the 411 once | the 411 and its reason, 20 of 20 |
| curl, 64 MiB in chunks | the 411 and its reason (0 bytes sent with its `Expect`, 0.5–1.0 MiB without, then it closes) | the same |
| `Expect` asked, refused, nothing sent, connection kept: the next request | a length: no answer; chunks: 200 | a length: no answer; chunks: 400 |

The guess held: with the waits, the client's write succeeded and its half-close failed in
the two cases in chunks every time, and the answer was still read whole in all 160
uploads, so on Linux a reset doesn't take what the client had already received (RFC 9112,
section 9.6, warns that elsewhere it can). The 58 chunks are 3.7 MiB sent before the reset
reached the client: a
test with a short body after the answer would have passed now and then, which is why the
new test's body is longer than a connection's buffers hold. So the 411 this branch added
for uploads in chunks was mostly never heard by a client that sends before it reads: it got
a broken pipe in place of "an upload must say how long it is". curl reads while it sends
and stops at the answer, so it was told either way.

**Decision.** The fault was the server's, so the library is fixed and the test left as it
was: tiny_http reads out a body in chunks as it does one with a length, the third change to
the vendored copy (`vendor/tiny_http/VENDORED.md`). Two things come with it, as for a body
with a length. The client decides how long the reading takes, and a body never finished
holds its request's thread until the connection closes. And the body announced is read
whether or not its client was told to send it, one of the two things RFC 9110 (section
10.1.1) has a server do that answers before the content came, the other being to close:
the last row's client, which neither sends nor closes, gets a 400 for its next request
where it got an answer, and curl closes there. VENDORED.md's example of CVE-2026-66752
changed with it (the body's first line is now read as a chunk's size), so it is written
anew and still answers twice. For the method: a raw-socket test that fails now and then
with `ENOTCONN`, `EPIPE` or `ECONNRESET` is the server closing on something unread, not the
machine; put a wait where the race is and it fails every time, and order the new test's
steps so that the worst order is the only one.

Not done: a bound on how much or how long a body is read out, which a body with a length
hasn't got either; closing in stages where tiny_http closes on a request it can't read (a
400 for a bad request line); and other systems than Linux.

**Reproduce.** `cargo test --release --test remote a_body_in_chunks an_upload_says`. For the
body left unread, take `ReadOut` away from around the decoder in
`vendor/tiny_http/src/request.rs`'s `new_request` and build again: the new test then fails
at its first part, and with that part cut out at its second, and so on. For the rate, the
test's binary (`cargo test --release --test remote --no-run` names it) run 800 times with
`an_upload_says_how_long_it_is --exact` beside 24 shells in `while :; do :; done`. For the
clients, a `serve` on a port of its own, a run made from a configuration that names model
files, and `PUT /api/runs/ID/files/model/vp.npy` in chunks: Python's
`http.client.HTTPConnection.request` with an iterator for its body, `encode_chunked=True`
and a `Transfer-Encoding: chunked` header; `curl -T file -H 'Transfer-Encoding: chunked'`,
with `-H 'Expect:'` to leave its expectation out; and for the waiting client, a socket
that sends the test's four requests with `time.sleep(0.3)` before the body and before
`shutdown(SHUT_WR)`.

## 2026-12-22 — The plain L2 baselines of Alfarhan et al. (2026): Marmousi and the Overthrust

**Question.** Alfarhan et al. (2026) invert the original Marmousi and the SEG/EAGE Overthrust
with a feature loss from a seismic foundation model, from starts where L2 fails
[@alfarhan2026]. Does this solver's L2 fail on the same surveys as theirs does? Their L2
runs are the baselines that any misfit of ours against cycle skipping would have to beat.

**Method.** Acoustic, as theirs: $v_s = 0$ and $\rho = 1000$ everywhere, explosions and
pressure receivers, no free surface, 16-node absorbing layers on every side, order 8, L-BFGS
on $v_p$ alone with the water held (`fixed_above`). Errors come from
`examples/overthrust-l2/vp_error.py`, inside the layers and below the water: the norm
$\lVert v - v_t \rVert / \lVert v_t \rVert$ and the RMS of $(v - v_t)/v_t$. The paper doesn't
define its "relative velocity error" further.

- *Marmousi* (`examples/marmousi-l2`): the original model [@versteeg1994] at 15 m
  (601 × 201). The start is the truth under a Gaussian of 300 m, as the paper says only
  "highly smoothed". 30 shots, 300 receivers, a 7 Hz Ricker, 4.1 s. Stage 1 is 50 iterations
  on what arrives before $|x|/3000$ m/s + 0.4 s; stage 2 is 100 on all of it. On noether's
  GTX 1080, 12.2 h (2026-11-30). Its errors came from that run's own script.
- *Overthrust 2D* (`examples/overthrust-l2`): SLIM's copy of the model
  [@aminzadeh1997overthrust; @aminzadeh1996]. The file holds squared slowness, 207 × 801 × 801
  at 25 m, the model's 187 samples under 20 rows of water; `make_model.py` drops those rows
  and puts its own 500 m back. The paper's slice is the 456th along y and the first 501
  samples along x. 30 shots 430 m apart and 501 receivers every 25 m, at the water's surface;
  a 5 Hz Ricker, 4 s, $\Delta t$ 1.9 ms. The start is 1500 m/s in the water, then linear from
  2000 m/s at the water's bottom to 6000 m/s at the model's. That is our reading of the
  paper's Figures 9 and 13, which give no numbers. Stage 1 is 100 iterations on what arrives
  before $|x|/1500$ m/s + 0.44 s (the water's direct wave, the Ricker's delay and a period),
  tapered over 0.2 s; stage 2 is 100 on all of it. On gauss's CPU with ten threads: 25.5 h,
  431 s an iteration.
- *Overthrust 3D*: the model's top 180 samples down, first 280 along y and first 400 along
  x, every other one: 200 × 140 × 90 at 50 m under ten nodes of water. 70 shots on a 1 km
  grid and 28,000 receivers every 50 m; 5 s, $\Delta t$ 3 ms; the same start profile. Stage
  1 alone for 17 iterations, where the paper's L2 stopped by its tolerance. At 50 m the
  water's shortest wavelength has 2.4 points; the plan warns, and the paper's grid is the
  same. On gauss's and noether's GTX 1080s, noether's as a worker over ssh: 42.1 h, about
  2.3 h an iteration. A gradient shot took 208 s on either card with its host's CPU idle, and
  up to 238 s beside a CPU job. The inversion held 32.5 GiB on gauss's host; the observed
  traces are 13 GB.

**Results.** The misfit left and the $v_p$ error (RMS below the water, norm in brackets):

| case | misfit left | start | end of stage 1 | best (iteration) | last | the paper's L2 |
|---|---|---|---|---|---|---|
| Marmousi | 1.7%; stage 2 12.4% | 0.160 | 0.161 | 0.155 (71) | 0.157 (150) | rises in stage 1 (its Figure 7) |
| Overthrust 2D | 6.3%; stage 2 27% | 0.157 (0.139) | 0.211 (0.199) | the start | 0.213 (0.201) | about 0.165, 0.188, 0.213 (read off its Figure 10) |
| Overthrust 3D | 9.1% | 0.177 (0.162) | | the start | 0.182 (0.171) | 0.266 to 0.240 |

- *All three are the paper's L2 failure*: the data fit and $v_p$ moves away. Every step was
  the full one at the first trial, with no restarts. L-BFGS converged smoothly to wrong
  models.
- *The 2D Overthrust follows the paper's curve.* Its error rises almost monotonically
  through stage 1, from 0.157 to 0.211. Stage 2 brings it back only to 0.207 by iteration
  130, and it ends at 0.213, the paper's value at 200 iterations. The best model is the
  start.
- *The 3D Overthrust moves away too, slowly*: from 0.177 to 0.182, while the misfit falls
  to 9.1%. The paper's 3D L2 went from 0.266 down to 0.240. Our start is not theirs: ours
  is 0.177 where theirs is 0.266. Their two starts differ by 0.10 and ours by 0.02, so their
  3D profile is probably not the 2D one, and ours uses one for both.

**Decision.** The baselines are in place. This solver's L2 fails on all three surveys as the
paper's does, and on the 2D Overthrust by the same numbers. A misfit of ours against cycle
skipping (envelope, W₂, AWI, traveltime first) can now be tried against a known failure.
The 2D Overthrust is the cheapest test, 431 s an iteration on gauss's CPU. The 3D numbers
compare with ours, not the paper's, until its start is known. The feature loss itself needs
the foundation model's weights and PyTorch, outside this solver, and isn't planned.

**Reproduce:** Marmousi: `python3 examples/marmousi-l2/make_model.py marmvel.hh`,
`vibe-rations run --shots examples/marmousi-l2/true.toml --out out/marmousi-l2/observed`,
`vibe-rations invert examples/marmousi-l2/start.toml`. Overthrust:
`examples/overthrust-l2/fetch.sh` (531 MB) and `make_model.py` (numpy and h5py), then
`vibe-rations run --shots examples/overthrust-l2/true-2d.toml --out
out/overthrust-l2/observed-2d` and `vibe-rations invert examples/overthrust-l2/start-2d.toml`.
For 3D, the same with `-3d` and `--gpu`, and `--worker` for a second card. `invert` keeps
only the latest model, so a watcher copied each iteration's `vp.npy` for `vp_error.py`.

## 2026-12-22 — The disk under a free surface and under water, and its coupling in three parametrisations

**Question.** Paper 2 asks what decides how an elastic inversion couples its parameters and
what error bars it can claim: the target, the survey or the parameters it is described by.
On the disk the $v_s$–$\rho$ coupling of the Gauss–Newton Hessian was 0.59 from every side,
0.84 from the top, 0.58 for the VSP and 0.09 for the crosswell (the transmission entry). Every
one of those surveys had absorbing boundaries, where marine data have a free surface and
water; and every one was in $v_p$, $v_s$ and $\rho$. How much of the coupling is the
parametrisation's: in the impedances $(I_p, I_s, \rho)$ or the Lamé parameters
$(\lambda, \mu, \rho)$, does density come apart?

**Method.** Three pieces of code, then the disk's blocks again.
(1) *Surveys* (`studies/hessian_study/surveys.rs`, `just surveys <case>`; a module of
`hessian_study`, so the report's experiments stay current). The four absorbing surveys are
transmission's configurations to the character (checked, so their runs are its runs bit for
bit). `surface` is the top survey under a free surface 50 m above its line; `seabed` puts
255 m of water (1500 m/s, 1000 kg/m³) under the free surface, explosions 10 m down, receivers
on the first solid node (260 m), the disk's centre at 810 m, 555 m below the seabed. LOH.1
under water (`studies/hessian_study/loh1_seabed.rs`, `just loh1-seabed <case>`): the posterior
study's 2D section of LOH.1 under 1025 m (`deep`) or 225 m (`shallow`) of water, explosions
50 m down, receivers on the first solid node, the rock free. Both keep `pml_sponge = 0`: the
side layers' plain damping reflects trapped waves (the LOH.1 entry), and every case drains
without it, run on with no sources: the free surface to $6.5 \times 10^{-8}$ of its peak at
6 s, the seabed to $2.6 \times 10^{-5}$ (falling by 0.46 every 0.6 s, the water's
reverberation off a seabed that reflects about two thirds), LOH.1 under 1 km of water to
$1.0 \times 10^{-3}$ at 20 s and under 225 m to $1.5 \times 10^{-4}$ by 10 s and
$6.2 \times 10^{-5}$ at 80 s, slowly, but never growing.
(2) *Noise* (`src/noise.rs`): Gaussian, band-limited by an eighth-order zero-phase
Butterworth, its rms a level times each component's own in each shot, one SplitMix64 stream
per shot, component and receiver through `crate::maths`, so the same seed is the same bits on
every machine and worker.
(3) *Parametrisations* (`src/parametrisation.rs`): the maps between $(v_p, v_s, \rho)$ and
either family, with first and second derivatives. A block in a family comes from Born runs of
that family's own bumps, $J\,\mathrm{diag}(q_0)$ at each node, so it is exact wherever the
model isn't homogeneous; the full Hessian's adds the change of variables' curvature applied
to the gradient. At a homogeneous start every node has the same Jacobian $C$, and there the
Gauss–Newton blocks are $C^T B C$ of the velocities' to $3 \times 10^{-9}$ (two shots of
`top`), so the four absorbing surveys' start blocks convert exactly from the report's data;
at the truth they don't (the top's $I_s$–$\rho$ at the centre would read $-0.66$ by the
start's $C$, where it is $-0.38$). The `_psf` cases of `top`, `surface` and `seabed` ran with
every family on four cloud cores (8 shots each; 28, 24 and 32 minutes); the top's velocity
blocks are the report's to every printed digit (diagonals to $3.6 \times 10^{-6}$).

**Results.** *The coupling with density at the disk's centre, Gauss–Newton at the start*
(the speeds' second parameter with $\rho$, then the first's):

| Survey | $v_s\rho$ | $I_s\rho$ | $\mu\rho$ | $v_p\rho$ | $I_p\rho$ | $\lambda\rho$ |
|---|---|---|---|---|---|---|
| top | 0.843 | −0.218 | 0.660 | 0.227 | −0.007 | 0.187 |
| top under a free surface | 0.849 | −0.119 | 0.707 | 0.234 | −0.017 | 0.189 |
| seabed | 0.784 | −0.013 | 0.803 | 0.412 | −0.028 | 0.352 |
| every side | 0.595 | −0.736 | −0.195 | 0.119 | −0.129 | −0.023 |
| VSP | 0.580 | −0.744 | −0.239 | 0.082 | −0.140 | −0.059 |
| crosswell | 0.088 | −0.882 | −0.783 | −0.005 | −0.253 | −0.222 |

No parametrisation takes density apart from every survey. The impedances do it for the
reflection survey (the top's $I_s\rho$ is a quarter of $v_s\rho$, $I_p\rho$ nil) and make
transmission worse (the crosswell's 0.09 becomes −0.88); the velocities do the opposite; the
Lamé parameters sit between, as what they hold does: a change of density moves $v_s$ as
$\rho^0$ at a fixed $v_s$, as $\rho^{-1/2}$ at a fixed $\mu$ and as $\rho^{-1}$ at a fixed
$I_s$. The top survey's
other points agree (right: 0.843, −0.246, 0.652; top edge: 0.813, −0.349, 0.558; outside:
0.850, −0.237, 0.679). The full Hessian at the start moves the top's centre by at most 0.06
(0.834, −0.207, 0.660), and at the truth the coupling is 0.804, −0.381 and 0.452: the
impedances still couple least there. A free surface over the top survey changes the coupling
little. Under water, with explosions in it and receivers on the seabed, $v_p$ couples with
$\rho$ nearly twice as much as from the top (0.41 against 0.23), the impedances take density
apart almost entirely at the start ($I_s\rho$ −0.013, $I_p\rho$ −0.028), and the Lamé
parameters couple it most ($\mu\rho$ 0.80, $\lambda\rho$ 0.35). At the truth the seabed's
three are 0.754, −0.219 and 0.527, the free surface's 0.756, −0.301 and 0.419: the 20% disk
moves the impedances' coupling away from zero, and the order stays.

*L-BFGS in each parametrisation* (`top_20_lbfgs_impedances`, `top_20_lbfgs_lame`: 200
iterations each on two cloud cores, 50 minutes; the velocities' run is the report's
`disk-top`), scored within 200 m of the centre in $v_p$, $v_s$ and $\rho$ as the disk study
scores, and in each family's own two parameters (the misfit as a fraction of the start's):

| Unknowns | misfit | $v_p$ error | $v_s$ error | $\rho$ cross-talk | first's error | second's error |
|---|---|---|---|---|---|---|
| $v_p, v_s, \rho$ | $1.5 \times 10^{-3}$ | 0.680 | 0.715 | 0.473 | | |
| $I_p, I_s, \rho$ | $1.1 \times 10^{-3}$ | 0.780 | 0.795 | 0.382 | 0.655 | 0.625 |
| $\lambda, \mu, \rho$ | $4.5 \times 10^{-3}$ | 1.236 | 1.066 | 0.956 | 0.914 | 0.902 |

The impedances hold density's cross-talk at about 0.39 from iteration 40 on (0.394, 0.388
and 0.382 at 50, 100 and 200), where the velocities' grows (0.394, 0.430, 0.473) and the Lamé
parameters' grows fastest (0.735, 0.837, 0.956). Between velocities and impedances the
cross-talk ranks as the coupling does. But less wrong density doesn't make better speeds: the
impedances fit the data better and end further from the true $v_p$ and $v_s$, while their own
parameters come closest (0.655 and 0.625, cosines 0.76 and 0.78). The data fix the
impedances; how they split into speed and density is still their weak direction. The Lamé run
is no test of the coupling: the disk's +20% in $v_p$ and −20% in $v_s$ is +204% in $\lambda$
and −36% in $\mu$, so its relative unknowns have ten times as far to go in $\lambda$, and its
$v_p$ never turns towards the truth (cosine −0.04). A disk that changes $\lambda$ and $\mu$ by
20% would test it.

*L-BFGS under a free surface and under water* (`surface_20_lbfgs`, `seabed_20_lbfgs`, the
velocities, 200 iterations on two cloud cores each, 46 and 60 minutes), scored as above:

| Survey | misfit | $v_p$ error | $v_s$ error | $\rho$ cross-talk | $v_p$ cosine | $v_s$ cosine |
|---|---|---|---|---|---|---|
| top | $1.5 \times 10^{-3}$ | 0.680 | 0.715 | 0.473 | 0.74 | 0.70 |
| top under a free surface | $1.2 \times 10^{-3}$ | 0.640 | 0.640 | 0.341 | 0.77 | 0.77 |
| seabed | $1.1 \times 10^{-3}$ | 0.587 | 0.694 | 0.412 | 0.81 | 0.72 |

Both do better than the top survey with every side absorbing. The free surface takes a
quarter off density's cross-talk (0.34 against 0.47), though at the start its coupling is
the top's (0.849 against 0.843). So the coupling at the centre at the start doesn't predict
the cross-talk by itself; why the surface helps isn't traced. Under water $v_p$ comes
closest (0.587), though its coupling with density is largest there (0.41), most likely as
explosions in water send only P waves down, which convert at the seabed. The cross-talk
there (0.41) sits between the other two.

*Noise* (`top_20_lbfgs_n10`, `seabed_20_lbfgs_n10`: 10% of each component's rms, white in
the band, 200 iterations, 50 and 62 minutes). The level is the record's, so what it is next
to the disk's signal depends on the survey. From the top the noise's energy is 2% of the
start's misfit (its rms 0.14 of the disk's signal); under water it is 69% (1.5 times the
signal), as the water's reverberations set each component's rms. From the top the noise
changes nothing: after 200 iterations $v_p$ 0.675, $v_s$ 0.719 and density's cross-talk
0.471, as without noise (0.680, 0.715, 0.473), the misfit 4% above the truth's. Under water
the misfit falls below the truth's at iteration 23, and the model goes on improving well past
that: $v_p$ is best at iteration 141 (0.704) and $v_s$ at 90 (0.827), then both turn away
(0.755 and 0.957 at 200) and density's cross-talk reaches 0.69. Stopping where the misfit
meets the noise (the discrepancy principle) would stop at iteration 23, where $v_p$ and $v_s$
have barely moved (0.940 and 0.948). Under water, then, when to stop decides the result, and
the misfit can't say when. Compare surveys at a noise level relative to the target's signal,
not to the record.

**Decision.** The coupling is the survey's in a given parametrisation, and the
parametrisation that removes it is the survey's too: report a coupling with the
parametrisation it is in, and compare surveys in all three. The inversion takes the impedances
and the Lamé parameters as unknowns (`[inversion] parameters`, the AGENTS note), and the study
inverts the disk in each (`_20_lbfgs_impedances`, `_20_lbfgs_lame`): on the top survey the
impedances' cross-talk is the least, as their coupling is, and their speeds are not the
better for it. Judge a parametrisation by the speeds and density it recovers, not by its
cross-talk alone. Still to run, on gauss and noether once the pod's
Claude Code is signed in again: the other surveys' family blocks (`edges_psf`, `vsp_psf`,
`crosswell_psf`; the well surveys' about 20 minutes each on a card, every side three and a
half hours), the posteriors on the free-surface and seabed surveys, the inversions in each
parametrisation on the other surveys, the other noisy runs (`_n3`, `_n30`, the edges' and the
free surface's `_n10`, the posteriors' `_final_n*`) and LOH.1 under water.

**Reproduce:** `just surveys top_psf`, `surface_psf`, `seabed_psf` (blocks in
`out/surveys/<case>/blocks.json`, each family's under `families`); `just surveys top_20_lbfgs_impedances` and
`top_20_lbfgs_lame`, `surface_20_lbfgs`, `seabed_20_lbfgs`, `top_20_lbfgs_n10` and
`seabed_20_lbfgs_n10` (`history.jsonl` and models beside it; a noisy run's first line holds the
misfit at the truth); `just surveys surface_ring` and `seabed_ring`, `just loh1-seabed
deep_ring` and `shallow_ring` (`RING_SECONDS=80` for the long one); the absorbing surveys'
conversions from the report's `blocks.csv` by $C^T B C$ at the start.

## 2026-12-23 — The Hessian for a change of Q on the cards

**Question.** The kernels for a change of $1/Q$, in the Born run and the Hessian's products
and in the block between nodes (the two entries of 2026-12-21), had passed their
bit-for-bit tests only on the host's compiler and through PoCL's OpenCL. Do they give the
CPU's bits on a real card?

**Method.** Main at 108861e, where both had merged, built offline in gauss's dev container.
The library's fourteen card tests ran on gauss's and noether's GTX 1080s (driver 550,
NVRTC 12.4, NVIDIA's OpenCL 3.0) with `VIBE_RATIONS_CUDA_REQUIRED=1` and
`VIBE_RATIONS_OPENCL_REQUIRED=1`, so a missing card or driver fails a test. The tests step,
make and rebuild a gradient, make the Born run and a product, and make a block between
nodes on three to seven cases each, the lossy ones included, and compare every array with
the CPU's bit for bit. Where a case attenuates, a product's change moves every node's
$1/Q_p$ and $1/Q_s$, and a block has five parameters a node. The cards were taken through
the queue's hold gate while every lane was idle.

**Results.** All fourteen pass on both cards, through CUDA and through OpenCL. Each device
the tests opened, 30 a route on each card, reported the CPU's arithmetic. The tests took
107 s on gauss and 96 s on noether.

**Decision.** On a card, the Born run, the Hessian's products and its entries between
nodes take a change of the quality factors with the CPU's bits, by both routes. What a
product or a column for $Q$ costs beside an elastic one is still not measured.

**Reproduce.** In the dev container, `cargo test --release --lib --no-run`; then, on the
host of a machine with a card, the binary it names with `VIBE_RATIONS_CUDA_REQUIRED=1
VIBE_RATIONS_OPENCL_REQUIRED=1` and the filters `a_gpu_ an_opencl_device_ nvrtc_compiles
--test-threads 1`.

## 2026-12-23 — Calibrating the Hessian's error bars

**Question.** The posterior of 2026-12-02 ("Error bars and cross-talk from the Hessian")
claims a standard deviation for every unknown, but nothing held those error bars against
errors whose distribution is known: its data held no noise, and its `_drawn` cases compared an
L-BFGS model without the prior, from noise-free data, with error bars for noise it never drew.
Over many truths and noise draws, do the errors of the posterior's mean fall within the bars
as often as the bars claim? And with data from a finer grid, so that the inversion's operator
is not the one that made them?

**Method** (`studies/posterior_calibration.rs`, `just posterior-calibration <case>`; a new
file, so the report's `hessian/posterior-*` data stay current; it shares `studies/posterior/`).
Simulation-based calibration [@talts2018] of the linearised Gaussian posterior
$C = \sigma^2 L(\sigma^2 c\,L^TGL + I)^{-1}L^T$ on the disk's top survey (the 161 × 161 grid
at 10 m, 8 forces 50 m inside the top layer, 56 two-component receivers, 1.1 s, the free
region 400 m round the disk's centre: 5,025 nodes, 15,075 unknowns, 77,763 whitened ones).
Each draw $k$ is the experiment the posterior describes:

1. a truth $x = \sigma L z$, $z$ white and seeded by the draw alone, $\sigma = 0.04$ and 80 m
   smoothing, as `_drawn`'s; a draw with $v_p/v_s < 1.45$ anywhere is set aside;
2. its traces, with Gaussian noise white to 25 Hz and nothing above (a wall in the frequency
   domain, so that a trace's noise has the $2BT$ independent values the posterior counts),
   seeded by draw, shot, component and receiver, at one level fixed before any data are seen:
   rms $\eta$ times the start's traces' rms over the whole survey. The misfit is then the plain
   L2 one (`balance = false`), $c = 2BT/(S s^2)$ for that rms $s$ and $S$ samples a trace;
3. the posterior's mean, $\arg\min_z\, c\,\chi(\sigma L z) + \frac12\|z\|^2$, by L-BFGS in $z$
   with the approximation's inverse as its first inverse Hessian, to a Newton decrement of 1;
4. two tests. Along each eigenvector $u_i$ of the start's approximation of $L^TGL$,
   $t_i = u_i^T(z_{\rm MAP} - z)\sqrt{1 + \sigma^2 c\,\mu_i}$ is a standard normal number if
   the bars are right, independent of the others: its mean square, pooled over draws by the
   data's share of the direction $\sigma^2c\mu/(1+\sigma^2c\mu)$, must lie within
   $1 \pm 1.96\sqrt{2/n}$. And at every free node the error over the posterior's standard
   deviation there, whose share within 1 and 2 should be 68.3% and 95.4%.

The approximation is the start's, made once (384 products, 2,387 s on four cloud cores, 368
eigenpairs kept, its left-out trace 0.45) and kept for every case: the plain misfit's
Gauss–Newton Hessian at the start depends on neither the truth nor the noise. At 30, 10 and
3% noise $\sigma^2 c$ is 0.21, 1.9 and 21, and the data's degrees of freedom 23, 55 and 105.

**What failed first.** (1) The report's balanced misfit, with noise $\eta$ times each
component's rms in each shot of the *observed* traces. That noise depends on the truth: a
vertical force's $v_x$ along the line of receivers through it is nearly all the target's own
scattering, so a draw's balancing weight for it was half the start's to a fifth of it, and the
posterior made at the start held a different noise in every draw (its $t_i$ by share 0.45 to
1.9 across draws, the misfit at the truth 27,100 below its expected $N$). Hence one fixed
level and the plain misfit. Seeded noise relative to the *clean* traces, with weights from the
noisy ones (PR 56's), would also leave the claimed information short by $1 + \eta^2$. (2) The
approximation's own inverse as L-BFGS's first inverse Hessian sent the first step 48 times too
far along directions the data resolve and it missed (64 products at the time), and $v_p$ below
$v_s$: beyond its eigenvectors it now takes the largest curvature the left-out trace allows.
(3) A decrement of $10^{-2}$ is out of reach: single-precision wavefields hold it near 0.3.
1 spread over hundreds of directions moves a $t_i$ by a few hundredths.

**Results** (top survey, eight draws a level and seven kept; the mean square of the $t_i$ by
the data's share, with the count and the 95% range in brackets; then the share of the target's
nodes within one standard deviation):

| case | share < 0.1 | 0.1–0.5 | 0.5–0.9 | ≥ 0.9 | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|---|
| 30% | 0.96 (2226; 0.94–1.06) | 0.95 (238; 0.82–1.18) | 0.84 (84; 0.70–1.30) | 0.66 (28; 0.48–1.52) | 0.76 | 0.68 | 0.61 |
| 10% | 0.97 (1876; 0.94–1.06) | 0.90 (350; 0.85–1.15) | 1.10 (238; 0.82–1.18) | 0.93 (112; 0.74–1.26) | 0.75 | 0.74 | 0.60 |
| 3% | 0.93 (1505; 0.93–1.07) | 1.03 (336; 0.85–1.15) | 0.99 (350; 0.85–1.15) | **1.36** (385; 0.86–1.14) | 0.84 | 0.86 | 0.58 |
| 10%, 5 m data | 0.97 | 0.91 | 1.10 | 0.96 | 0.76 | 0.73 | 0.61 |
| 3%, 5 m data | 0.94 | 1.05 | 1.02 | **1.41** | 0.85 | 0.85 | 0.59 |
| 30%, 5 m data | 0.96 | 0.95 | 0.85 | 0.66 | 0.76 | 0.68 | 0.61 |

Each bin counts the $t_i$ of the seven draws kept: draw 7 is set aside at every level, its
$v_p/v_s$ falling to 1.37. The bracket is the 95% range of a mean square of that many standard
normal numbers. The last three columns are the share of the target's nodes (within 200 m of
the disk's centre) whose error lies within one posterior standard deviation, 68.3% if the bars
are right; within two it is 89–100% everywhere, against 95.4%.

(1) **At 30% and 10% the error bars hold.** Every bin lies in its range, the best-resolved
directions' too (0.66 of 28 values, 0.93 of 112). The misfit at the truth exceeds its
expectation $N = 49{,}280$ by 113 on average, the noise's own scatter ($\pm 314$), and at the
posterior's mean the residual's excess, counted with the data's degrees of freedom, is the
same to within 20: the mean fits as much of the noise as the posterior says it can, no more.

(2) **At 3% the start's Hessian claims too much along the directions the data hold nine
tenths of.** Their errors are 1.36 times the claimed variance (1.17 times the standard
deviation), and that in every one of the seven draws (1.07 to 1.78; one draw's 55 values have
the range 0.63–1.37). The excess lies at ranks 16–55 (1.65 and 1.36 for ranks 16–30 and
31–55), not in the first fifteen (1.09, 1.03), and is gone from rank 56 on (0.93–1.04). It is
not the mean's convergence: a Newton decrement under 1 accounts for at most one unit of the
$t_i$'s sum of squares, against an excess of 20 a draw.

(3) **Linearised at each draw's own mean, the bars hold at 3% too** (`top_3_map`, draws 0 to
2, 128 products each and 112 eigenpairs kept, 20 minutes a draw): the best-resolved directions'
mean square is 0.96 (170 values, range 0.79–1.21) and that of shares 0.5–0.9 is 1.04, where
the start's Hessian gave 1.39 and 1.11 on the same three draws. The two Hessians differ little
in size: along the start's first 55 eigenvectors the mean's curvature is 0.88–1.38 of the
start's (medians 0.97–1.05 by draw), and the two subspaces of 55 directions share all but one
or two of them (the median cosine of their principal angles is 0.997). That small turn is
enough. Along a direction the data hold nine tenths of, the claimed variance is a tenth to a
hundredth of the prior's, so a component of a few per cent along a direction they hold little
of adds the prior's variance times its square and doubles it. The variance the mean's
approximation gives along the start's best-resolved directions is 1.38 times the start's
claim (1.43, 1.31 and 1.39 by draw), against the 1.39 observed (`start_against_mean`). For
shares 0.1–0.9 it gives 1.23 and 1.40 against 1.14 and 1.11 observed: there the start's
directions reach past the mean's 112, which count as unresolved, so the reckoning errs large.
At 10% the same turn mixes in a tenth as much, as $\sigma^2 c$ is a tenth.

(4) **Node by node the test is weak, and says little more.** The error fields are smooth: the
free region holds about 25 of the prior's correlation areas and the target about six, so a
draw's share within one standard deviation scatters by about $\pm 0.1$, and seven draws pin
the mean to $\pm 0.04$–$0.11$. $\rho$'s bars come out a little narrow at every level (0.58–0.61
of the target's nodes within one, rms 1.04–1.11) and $v_p$'s a little wide (0.75–0.84), each
within about two standard errors. At the mean $v_p$'s come out narrow (0.55 in three draws,
rms 1.16). An approximation that leaves directions out can only make bars wider, so the exact
ones at the mean would be narrower still; three draws can't say whether that is more than
chance.

(5) **Data from the 5 m grid.** At 10% the bars still hold: every bin in its range, the
coverage within 0.01 of the 10 m data's, the $t_i$ moved by an rms of 0.02 to 0.16 of a
standard deviation (by share bin, most for the best-resolved). The misfit at the truth now
exceeds $N$ by 56,479, more than the noise's whole budget, but all of it lies within 35 m of
the sources (`grids_apart`): of the start's traces on the two grids, the 24 within 15 m of a
source differ by 0.17 of the survey's rms and the 32 at 15–35 m by 0.021, while beyond 35 m
they agree to $3 \times 10^{-4}$, the point force's baseline against Stokes. That is the
force's near field, which 10 m samples poorly, and it arrives before anything the free region
scatters (150 m below the sources), so the model can't fit it and hardly tries. At 3% the
5 m data's near field is twelve times the noise's whole budget (an excess of 627,800 over
$N$), and still the bars come out as with the 10 m data: 1.41 along the best-resolved
directions against 1.36, the other bins in range. It does reach the mean a little: the $t_i$
move by an rms of 0.03 to 0.37 of a standard deviation, most along the best-resolved
directions. At 30% the 5 m data change nothing beyond the second decimal.

**Decision.** On this survey the posterior's error bars, linearised at the start, can be
trusted where the data hold up to about 55 degrees of freedom (noise of 10% or more), with data
from the inversion's grid or a finer one. Where the data hold more, linearise at the posterior's
mean, as a Laplace approximation does: from the start, the errors along the best-resolved
directions come out 1.17 times the claimed standard deviation, and only a test along those
directions shows it, as node by node it hides in the scatter. For paper 2: quote error bars
from the Hessian at the posterior's mean, with this test beside them, and don't read
node-by-node coverage from seven draws as more than a rough check. The 5 m grid differs from
the 10 m grid only in the force's near field, which never reaches the model, so this is no test
of a model error the inversion could take for structure; that needs data whose error does reach
it (attenuation left out of the inversion, or data from another stencil order). Still to run:
the survey with sources on every side (`edges_30`, `edges_10`, `edges_10_map`, on gauss), and
more draws at the mean to settle $v_p$'s bars there.

**Reproduce.** `just posterior-calibration top_30` (40 minutes for the start's approximation
on four cloud cores, kept in `out/posterior-calibration/start-top-r384/`, then 2–7 minutes a
draw), then `top_10`, `top_3`, `top_10_fine`, `top_3_fine` and `top_30_fine`;
`CALIBRATION_DRAWS=3 just posterior-calibration top_3_map` (20 minutes a draw);
`just posterior-calibration start_against_mean` after it, and `grids_apart`. Each case writes
`draw-<k>.json`, `t-<k>.csv` and `summary.json` into `out/posterior-calibration/<case>/`.

## 2026-12-23 — Nothing on a run server before Run: the run planned on the page

**Question.** A page `vibe-rations serve` serves set a run up on the server, paused, for
every configuration it showed (an example, an Apply, an opened file), only to show its
model, its numbers and its empty traces; the server held that run's wavefield until the page
let it go (another configuration, or the page going) or, failing that, for an hour (D7).
Headless Chromium against a server found 8 MiB of the server's memory in use after the page
opened on explosion-2d, then, after each example, 40–41 MiB (explosion), 72 (layered),
307–308 (loh1), 679 (loh3) and 930 MiB after a link's 301 × 301 × 201 grid was applied, with
a set-up of up to 1.5 s before the picture. Can the page show what a set-up would show
before the first step without asking the server for anything, and make the run there at the
first Run? What does it then show that is the plan's and not a set-up's, and where can it
not?

**Method.** (1) **A planner on the page** (`web/src/planned.rs`, lib.rs's `Planned` and
`Planning`, config.js's `planned()`): a run's info, the model under a plane and its traces
before the first step, from the configuration, its plan (`memory::preview`, which the page
already made for the memory line) and the model files the page holds, without building the
model or a solver. It repeats what the set-up does: how `Model::from_files` reads and checks
a model and in what order, `Model::fill_sphere` for each node a sphere may hold, the shade
`snapshot` gives the nodes of the absorbing layers, the CPML of [@roden2000;
@komatitsch2007] whose widths `cpml::layer_widths` gives, and `RunInfo` as a struct literal.
A layered model's values come from a column of 1 × 1 × nz nodes set up with the spheres
taken out. (2) **Held to a set-up bit for bit** by native tests (`planned::tests`, in `just
unit`): the model under every plane through each node along an axis (up to 64, else a spread
with the layers' edges) against `View::underlay`, the info against `View::info`, the traces
against `View::traces_npy`, each refusal's words against `Simulation::with_files`, over
every example and fixture of the page's tests, Marmousi2's seven distinct grids, boundaries
and models from its files, twelve cases made to trip it, 25 refusals, and seeded fuzzes of
60 layered models and 60 from files, with spheres. `planned.rs` was also fuzzed against
`Simulation::with_files` with 1,200 layered configurations (three seeds of 400), an
unphysical layer one time in eight, under the harness of the design's prototype, which is
not in the repository. (3) **The run made at the first Run** (remote.js's
`create`: `POST /api/runs`, a PUT per model file, a start not paused), with a generation
that every replacing action renews; the race harness of the design's engineering review (a
run attached while Run's start was on its way; the page going while a model file was; a view
changed meanwhile) as unit tests, and so an inversion started or attached and Run's run
deleted while a file is on its way. (4) **End to end against a server of its own**
(`web/e2e/before-run.test.mjs`): every example, an Apply, an opened `.toml` with model
files, the 3D box, the Plan and FWI tabs, the page hidden and shown from the back-forward
cache, every request under `/api/` recorded and the server's resident memory read from
`/proc` before Run; then Run. The picture before Run against an API-made paused run of the
same text attached in a second page, its section's pixels hashed, at 1280 × 900 and as a
phone (412 × 915, a pixel ratio of 2.625). A grid of 1201 × 1201 × 801 nodes and an
unphysical layer. G1's and G2's pins and the new unit tests each shown to fail with what
they pin taken out. (5) **Costs** on the
page's thread: the planner's in WebAssembly under Node, medians of five; in Chromium with
the built page, medians of five, the CPU slowed four times by the DevTools protocol's
`Emulation.setCPUThrottlingRate` and not, the longest the page waited for a turn being the
largest gap between messages a `MessageChannel` sent itself meanwhile. (6) The new words
measured in 14 px DejaVu Sans (CI's font), forced on the page, at 320, 360, 412 and 1280 px.

**Results.**

| what is held | count | differ |
|---|---|---|
| examples and fixtures, info whole | every one | 0 |
| Marmousi2 from its files | 7 grids, boundaries and models | 0 |
| cases made to trip it | 12 | 2, in the plan's fields alone (below) |
| refusals, in the set-up's words | 25 | 0 |
| seeded fuzz, layered / from files | 60 / 60 | 0 |
| fuzz under the prototype's harness | 1,200 | 0 refused by the page alone, 0 in other words |

Of those 1,200, both took 643, both refused 292 in the same words, and 265 were
left to the set-up, the page saying so (it refused 263, took 2): a layered model with
spheres whose layers alone are unphysical, where only the model built whole can say whether
the spheres hide every such node and which node a set-up names first.

| before Run | before B3 | now |
|---|---|---|
| the server's memory | 8 MiB, then 9–679 MiB an example (930 for a link's 301 × 301 × 201) | 7.2 MiB after all of G1's walk (pinned under 32) |
| asked of the server | a run made, set up paused, its pictures; the last forgotten | `GET /api/info`, `GET /api/runs`, `POST /api/estimate` (the FWI tab) |
| runs on the server | one for each page open | none |
| the picture | the paused run's | the same pixels, info text and Traces bytes |

The pixels matched for explosion-2d's Model and Both, explosion's 3D box, and on the phone
explosion-2d's Both and loh1's Model. Run sends one `POST /api/runs`, the PUTs and one
start, and the run reaches Done. The 1201 × 1201 × 801 grid's memory line says 90 GiB, more
than the server has available, before Run, and Run says "The run didn't start: the server
hasn't the memory for it now (the run needs 90 GiB and only 14 GiB is available); finished
runs it holds can be deleted from the list of runs", leaving no run; the layer is refused at
load in the set-up's words, Run disabled. A set-up of 401 × 401 × 301 nodes (4.3 GB) took
3.7 s, which the start's answer waits for.

| on the page's thread | loh3 | Marmousi2 whole, a sphere | 301³ from whole-grid files |
|---|---|---|---|
| the plan, made before B3 too (Chromium) | 0.8 ms | 1.8 ms | 182 ms |
| the survey and info, one task (Chromium) | 0.6 ms | 9.8 ms | 526 ms |
| slowed four times | 0.7 ms | 47.6 ms | 2,593 ms |
| in pieces: the longest wait for a turn | 1.1 ms | 14.8 ms | 33 ms (30 pieces) |
| slowed four times | 5.8 ms | 36.5 ms (3 pieces) | 48 ms (112 pieces) |
| the same text and files again | 0.5 ms | 1.0 ms | 0.2 ms |

The pieces were timed later than the one task, on a machine then slower: in the same runs
the 301³ survey took 794 ms in one task and 825 ms in all in pieces (4,331 and 4,472 ms
slowed), 4% more. Under Node: 0.6 ms for loh3 and the explosion, 11 ms for Marmousi2 with
its sphere, 125 ms for 1001 × 1001 × 501 nodes with two spheres; a plane 0.2–2.5 ms, 11–24
ms for that grid, the heap growing by a plane's four arrays (31 MiB). The status words,
in 14 px DejaVu Sans forced on the page, the name's too: on a phone the status shares a line
with the page's name, whose letters end at 181 px, and keeps its right edge, so the room
for its words, after its dot and the 12 px gap, is 18 px at 320, 58 at 360, 73 at 375, 88
at 390 and 110 at 412. The first measure of B3's words, "Setting up on the server" (170.4
px) and "Sending vp.npy, 2 of 3" (158.1) against "Starting the solver again" (173.4), the
widest the status line said before, found 10 px before the theme's select at 320, 360 and
412 px and missed the name: those words ran 48 px into its letters at 412 and 100 at 360.
So Run's set-up says "Setting up", the page's word for any set-up (72.3 px), and a file on
its way is named, its name cut from its start to no fewer than eight characters, else
counted ("Sending 1 of 3", 101.6), else not said, in the room beside the name and no more
than 173.4 px: at 412 "Sending 1 of 3" with 8 px to spare, at 1280 "Sending vp.npy, 1 of 3"
whole. At 320 and 360 px no status fits beside the name in this font, the page's before B3
neither ("Ready to run", 89.9, runs 20 px into the letters at 360, "Setting up" 2): that is
the header's layout, left as it was. A visitor's file name is cut from its start ("Sending
25m-smooth1000-vp.npy, 1 of 3", 287.4 px, widened a 320 px page to 408). "Not started" is
79.1 px.

**What is the plan's, and where.** `memory_bytes` and `memory` are the plan's run's always
(in 64 bits: the page's WebAssembly is 32-bit). Where spheres hide a layer or another
sphere, or an elastic sphere's speeds aren't single-precision numbers, so are `dt`,
`dt_stable`, `steps`, `duration`, `samples`, `sample_interval`, `first_sample_time`,
`slowest_wave`, `points_per_wavelength`, `band` and `warnings` (`THE_PLANS` in planned.rs's
tests, which name them as the only fields that may differ): the plan counts every layer and
sphere, the hidden too, and `Model::extremes_in` takes an elastic sphere's speeds as
written. `kernels` is the server's, from `GET /api/info`; absent until Run, not guessed:
`setup_seconds`, `subnormals`, `device`, the speed and `slabs`. At Run the server's info
replaces the plan's, and its step total the page's (case b: 65 steps planned, 34 run). **The
one exception** to nothing on the server before Run: a configuration the page can't plan
though it may run, model files too large for its WebAssembly or layers no rock could be
under spheres that may cover them (the 265 above), is set up there paused to show it, as
before, the info list saying why.

**Decision.** The page plans; the server is asked for nothing about a configuration until
Run, which makes the run. The planner repeats the set-up rather than sharing it, since
nothing under `src/` changed: the native tests are what bind it, and a change to how a model
is read, checked or shaded, or a field added to `RunInfo`, fails `just unit`. The survey
goes a depth at a time for 30 ms between the page's turns and is kept for the same text and
files. AGENTS.md's notes "The model before Run is planned on the page" and "The page's runs
on the server" say the rest. Not done: the plan of whole-grid files is still one task (182
ms, 965 slowed); a set-up longer than the start's patience (20 s) reads "Reconnecting…"
until the start sent again finds it started. Whether a link may now open at once, rather
than wait for Apply, was the owner's decision: at once (2026-12-23), but for a link the
page can't plan, which the server would set up to show it and which still waits.

**Reproduce.** `cargo test --release -p vibe-rations-web planned` (Marmousi2's after `just
marmousi2`); `node --test web/e2e/before-run.test.mjs` after `cargo build --release` and
`just web` (its diagnostic gives the server's memory); `node --test web/test/remote.test.mjs
web/test/config.test.mjs`. The costs: the built page's `config.js` and `pkg/` in Chromium,
`planned()` and `new Planned` on loh3, `examples/marmousi2/whole.toml` with a sphere of
1.6 km and 301 × 301 × 301 nodes of float32 files, each timed with a `MessageChannel` pinging itself, with
`Emulation.setCPUThrottlingRate` at 4 and 1.

## 2026-12-23 — Newton where the waves scatter many times

**Question.** The disk study (2026-12-01) and the probe after L-BFGS (2026-12-11) found L-BFGS
ahead of truncated Gauss–Newton and full Newton at equal work. The publishability review asked
whether that holds only where the target scatters weakly: Métivier et al. [@metivier2013] found
the opposite on two concrete foundations, 4000 m/s in soil of 300 m/s, seen from all sides,
where only full Newton converged, L-BFGS and Gauss–Newton stopping in their line searches.
Their reason: waves scattered back and forth between strong bodies make the full Hessian
indefinite, which neither L-BFGS's curvature nor Gauss–Newton's can be. So: (1) how far from
linear were the disk's data, and how far are a target like theirs? (2) At equal work, does full
Newton beat L-BFGS on such a target?

**Method** (`studies/hessian_study/contrast.rs`, `just hessian-contrast <case>`, c08af67). The
disk study's set-up in everything but the target: the Poisson solid, the 1.2 km square at 10 m,
32 shots on all four sides or 8 on the top, the free circle 400 m in radius, L2 with the
balancing weights, the illumination preconditioner, the costs of each kind of run (a forward run
0.2508 of a gradient, a Gauss–Newton product 1.702, a full one 2.878). The target: two disks
60 m in radius whose centres lie 100 m left and right of the centre, 80 m of background between
them, faster in $v_p$ and $v_s$ by a fifth (`pair_20`, for the nonlinearity alone), by half
(`pair_50`) or twice as fast (`pair_100`), $\rho$ unchanged, so that any $\rho$ is cross-talk.
The inversions may take $v_p$ and $v_s$ to 2.5 times the background. Start and truth share
$\Delta t$, which the faster truth sets (1.280, 1.287, 1.029 and 0.772 ms for the disk and the
three pairs). How far from linear, for the disk at 20% and each pair: the Born error
$\lVert \Delta d - J\Delta m\rVert / \lVert \Delta d\rVert$ over every trace of every shot
($\Delta m$ the truth less the start, $\Delta d$ their traces' difference, unweighted); the
misfit along the straight path $m_0 + t a$ from the start ($t = 0$) to the truth ($t = 1$); and
the curvature along it, $a^T G a$ and $a^T H a$, set beside the path's own: the curvature
$k^* = 2(f(1) - f_0 - g^T a)$ of the parabola through $f_0$, the slope $g^T a$ and $f(1) = 0$.
The inversions: each method until its work reaches 250 gradient runs per shot (about the disk
study's 200 L-BFGS iterations); truncated steps of at most 10 products to a relative residual of
0.1, as the disk study's.

**Results: how far from linear** (relative to the start's misfit $f_0$; GN and full: the
curvature along $a$, and in brackets what that quadratic model predicts at the truth, where the
misfit is 0):

| Target, survey | Born error | $f(0.5)$ | $f(1.2)$ | $k^*$ | GN | full |
|---|---|---|---|---|---|---|
| disk 20%, edges | 0.94 | 0.42 | 0.12 | 0.01 | 1.78 (0.88) | −0.73 (−0.37) |
| disk 20%, top | 0.95 | 0.60 | 0.43 | 0.22 | 1.90 (0.84) | 2.08 (0.93) |
| pair 20%, edges | 0.57 | 0.22 | 0.03 | 2.48 | 3.09 (0.31) | 2.93 (0.22) |
| pair 20%, top | 0.63 | 0.29 | 0.05 | 1.29 | 2.08 (0.39) | 0.57 (−0.36) |
| pair 50%, edges | 1.30 | 0.21 | 0.02 | 2.54 | 5.70 (1.58) | 2.61 (0.03) |
| pair 50%, top | 0.95 | 0.36 | 0.06 | 0.23 | 2.12 (0.94) | −0.46 (−0.34) |
| pair 100%, edges | 2.48 | 0.18 | 0.01 | 2.53 | 13.7 (5.59) | 1.41 (−0.56) |
| pair 100%, top | 1.02 | 0.35 | 0.04 | 0.40 | 2.60 (1.10) | 2.22 (0.91) |

None of the misfits rises along the path: no case is cycle-skipped on the way to its truth. But
none is near linear either, the disk included: its Born error is 94%, from all sides the misfit
falls in a straight line ($k^* \approx 0$) and the full Hessian's curvature along the true update
is negative. The disk was not a weak scatterer for these data: transmitted through 200 m of $v_s$
20% slow, S arrives 29 ms late, a large part of a period at 10–25 Hz. Gauss–Newton overestimates
the path's curvature in every case, and from all sides more as the contrast grows: 1.25 times for
the pair at 20%, 2.2 times at 50% and 5.4 times at 100%, as the Born error grows from 0.57 to 1.30
and 2.48; the full Hessian has it within 18%, 3% and 45% short. From the top the path is nearly
straight at 50% and twice the speed, as for the disk, and both models are poor at every
contrast.

**Results: at equal work, from the top** (the pair at 50%; the misfit relative to the start's,
the errors of $v_p$ and $v_s$ relative to the target's own, and $\rho$'s cross-talk, all over the
target's circle; Gauss–Newton's and Newton's last rows at 251 and 259):

| Work | L-BFGS | Gauss–Newton | full Newton |
|---|---|---|---|
| 25 | 0.023, 0.956, 0.947, 0.220 | 0.088, 0.982, 0.975, 0.172 | 0.468, 0.992, 0.974, 0.129 |
| 50 | 0.0095, 0.935, 0.908, 0.251 | 0.018, 0.950, 0.936, 0.223 | 0.313, 1.008, 0.895, 0.249 |
| 100 | 0.0036, 0.888, 0.831, 0.282 | 0.010, 0.936, 0.916, 0.238 | 0.045, 0.994, 0.900, 0.223 |
| 150 | 0.0020, 0.852, 0.778, 0.294 | 0.0064, 0.922, 0.894, 0.252 | 0.011, 0.979, 0.879, 0.236 |
| 250 | 0.00076, 0.790, 0.694, 0.303 | 0.0040, 0.905, 0.860, 0.264 | 0.0057, 0.958, 0.857, 0.247 |

L-BFGS leads at every work, as on the disk: it reaches Gauss–Newton's last misfit at 93 gradient
runs a shot of 251, and full Newton's at 73 of 259. At those misfits its $\rho$ cross-talk is
0.277 and 0.266, against their 0.264 and 0.247: the Hessian's steps leave a little less $\rho$
for the misfit they reach, as on the disk, and much more error in $v_p$. Full Newton's first two
steps took the indefinite model at its word: the first met negative curvature after six products
and was cut to the largest change allowed, predicting a fall of 13.1 where the misfit was 4.0 and
fell by 2.1; the second predicted 7.1 and got 0.62. From the third step on, both truncated
Newton methods predicted their falls to a few per cent, and every inner solve ran out of its ten
products with the residual at 0.15–1.1 of the gradient: the step is short of the Newton step,
and L-BFGS's cheap steps go further for the work. At the end the full Hessian's blocks at the
disks are Gauss–Newton's to two or three figures; at the start the full one's $v_p$ diagonal was
2.4 times Gauss–Newton's, all positive.

**Results: at equal work, from all sides** (as above, the pair at 50%; every method's last row
at 250 gradient runs a shot):

| Work | L-BFGS | Gauss–Newton | full Newton |
|---|---|---|---|
| 25 | 0.0021, 0.433, 0.322, 0.163 | 0.047, 0.693, 0.461, 0.226 | 1.0, 1.0, 1.0, 0 (no step yet) |
| 50 | 0.00023, 0.405, 0.300, 0.113 | 0.00063, 0.400, 0.305, 0.122 | 0.081, 0.817, 0.564, 0.434 |
| 125 | 0.000069, 0.303, 0.290, 0.092 | 0.00012, 0.370, 0.297, 0.107 | 0.00062, 0.386, 0.320, 0.161 |
| 250 | 0.000013, 0.247, 0.270, 0.083 | 0.000075, 0.331, 0.292, 0.098 | 0.00012, 0.357, 0.308, 0.130 |

L-BFGS leads here too, on every score at the end: it reaches Gauss–Newton's last misfit at about
120 gradient runs a shot and full Newton's at about 90. Gauss–Newton keeps level with it in the
model up to about 90, then falls behind. Full Newton's first step, from the start where the
full Hessian's parabola along the true update had predicted the truth's misfit to 3%, predicted
a fall of 11.6 where the misfit was 3.03, and got 1.43: the conjugate gradients' direction is not
the true update, and along it the quadratic model was eight times too deep. The step took
$\rho$'s cross-talk to 0.41, which the next eight steps worked down to 0.13. Its second step's
prediction held to 4%, the next three to 15%, and from the seventh on to three figures; every
inner solve but the second used all ten products. Gauss–Newton's first two steps fell 51% and
16% further than it predicted (its curvature too large, as the nonlinearity check found), and
from the third on its predictions held to three figures. At the start
the full Hessian's blocks at the disks differed from Gauss–Newton's (the $v_p$ diagonal 3.1 times
larger, $v_s$–$\rho$ coupling 0.27 against 0.58, all diagonals positive); at every method's last
model they agree to 4% or better.

**Results: at twice the speed, from all sides** (as above, the pair at 100%; each method's
model at its step nearest the mark: Gauss–Newton's at 27.6, 52.2, 107, 144 and 253 gradient runs
a shot, full Newton's at 34.2, 64.2, 94.2, 148.5 and 238.6, its steps 24–30 apart):

| Work | L-BFGS | Gauss–Newton | full Newton |
|---|---|---|---|
| 25 | 0.0074, 0.494, 0.367, 0.189 | 0.18, 0.693, 0.643, 0.219 | 0.21, 0.835, 0.696, 0.143 |
| 50 | 0.00094, 0.390, 0.315, 0.111 | 0.042, 0.576, 0.492, 0.205 | 0.15, 0.769, 0.645, 0.168 |
| 100 | 0.00012, 0.322, 0.317, 0.129 | 0.0020, 0.410, 0.346, 0.130 | 0.12, 0.727, 0.614, 0.179 |
| 150 | 0.000059, 0.292, 0.310, 0.136 | 0.00035, 0.345, 0.331, 0.121 | 0.0050, 0.504, 0.398, 0.186 |
| 250 | 0.000019, 0.261, 0.295, 0.129 | 0.00010, 0.307, 0.323, 0.127 | 0.00068, 0.372, 0.348, 0.137 |

Where the data are furthest from linear, L-BFGS still leads on the misfit, $v_p$ and $v_s$: it
reaches Gauss–Newton's last misfit at about 112 gradient runs a shot and full Newton's at about
56, and its $v_s$ is better than either's last from about 37 on. Gauss–Newton ends with the
least $\rho$ cross-talk, 0.127 against L-BFGS's 0.129, and at Gauss–Newton's last misfit
L-BFGS's was 0.131: as at 50%, the Hessian's steps leave a few per cent less $\rho$ for the
misfit they reach. Where the full Hessian should have helped, it cost. Its first two steps met
negative curvature after three and eight products and were cut to the largest change allowed,
predicting falls 8.7 and 6.0 times what they got (25.9 where the misfit was 5.0 and fell by 3.0;
then 5.7 against 0.94). The next two ran out of their ten products with the residual at
0.65–0.75 and predicted four to five times too much. Those four steps took 94 gradient runs a
shot to bring the misfit to 0.12, where L-BFGS was at $1.5 \times 10^{-4}$. The fifth step, its
inner solve converged in eight products, fell as predicted, by a factor of 6.7; the next three
fell 8–13% further than predicted, and from the ninth on the predictions held to 2%.
Gauss–Newton's first three steps fell 52–56% further than it predicted, its curvature too large,
as the check found; the next four got 72–88% of their predictions, and from the ninth on
98–100%. Its inner solves converged in three to eight products for five steps, then took all
ten. At the start the full Hessian's blocks at the disks differed from Gauss–Newton's more than
at 50% in the coupling and about as much on the diagonal: its $v_p$ diagonal 2.7–2.8 times
Gauss–Newton's, its $v_s$ and $\rho$ diagonals 0.37–0.50 of it, all positive, and its
$v_s$–$\rho$ coupling −0.07 and −0.16 against 0.58. At the last models of L-BFGS and
Gauss–Newton they are Gauss–Newton's to 2%, with $v_s$–$\rho$ coupling of 0.85–0.87 at the
disks' centres, 0.35 between them and 0.56 outside. At full Newton's own last model (its tenth
step, at 269 gradient runs a shot) the diagonals agree to 3% and the couplings to 0.02, but for
the $v_p$ diagonal at the disks' centres, 17–19% above Gauss–Newton's: the misfit there,
$4.8 \times 10^{-4}$, is nearly five times Gauss–Newton's last and 26 times L-BFGS's, and the
second-order part grows with the residual.

**Results: at twice the speed, from the top** (each method's model at its step nearest the mark:
Gauss–Newton's at 31.4, 49.7, 104.5, 141 and 251, full Newton's at 12.8, 39.9, 100, 160 and 250):

| Work | L-BFGS | Gauss–Newton | full Newton |
|---|---|---|---|
| 25 | 0.021, 0.979, 0.967, 0.199 | 0.040, 0.977, 0.970, 0.194 | 0.28, 1.000, 0.989, 0.100 |
| 50 | 0.0093, 0.970, 0.955, 0.224 | 0.019, 0.972, 0.969, 0.202 | 0.16, 1.003, 0.950, 0.186 |
| 100 | 0.0040, 0.952, 0.917, 0.258 | 0.0088, 0.968, 0.957, 0.222 | 0.034, 0.985, 0.946, 0.229 |
| 150 | 0.0023, 0.945, 0.890, 0.281 | 0.0071, 0.964, 0.949, 0.228 | 0.0090, 0.979, 0.940, 0.225 |
| 250 | 0.0010, 0.924, 0.860, 0.302 | 0.0050, 0.960, 0.931, 0.239 | 0.0064, 0.972, 0.932, 0.232 |

As at 50%: L-BFGS reaches Gauss–Newton's last misfit at about 86 gradient runs a shot and full
Newton's at about 72. The Hessian's methods end with less $\rho$ cross-talk because they moved
$v_s$ less: at Gauss–Newton's last $v_s$ error, which L-BFGS reaches at about 82, L-BFGS's
cross-talk is 0.245 against 0.239. From the top the cross-talk follows how far $v_s$ has moved,
whichever method moves it. Full Newton's first two steps met negative curvature, after four and
nine products, and the second and third predicted five times what they got. Gauss–Newton's
predictions held to 10% for seven steps, then fell to 0.33–0.84 of what it predicted: with the
misfit still at 0.5–0.7% of the start's, the second-order part is not negligible here, and at
Gauss–Newton's last model the full Hessian's $v_p$ diagonal at the disks differs from its own by
up to 13%. Yet full Newton, which has that part, ended behind it.

**Decision.** At contrasts of half again and twice the background, the data are as far from
linear as Métivier et al.'s argument needs: Born errors of 1.3 and 2.5 from all sides, the full
Hessian indefinite along the way, Gauss–Newton's curvature 2.2 and 5.4 times too large. There
L-BFGS stays ahead of truncated Gauss–Newton and full Newton at equal work in all four cases, on
the misfit and on $v_p$ and $v_s$, and every run used its whole budget. The Hessian's methods
save at most a few per cent of $\rho$ cross-talk for the misfit they reach. The full Hessian's
indefiniteness, which L-BFGS's curvature cannot follow, cost Newton its first steps rather than
helping it: truncated conjugate gradients stop where the curvature turns negative, and the cut
step's quadratic model promised up to eleven times the fall it got. So the negative result of
2026-12-01 and 2026-12-11 holds for strong multiple scattering at these contrasts: the Hessian
stays a probe, not an optimiser. Métivier et al.'s foundations were 13 times as fast as the
soil, from a homogeneous start, where L-BFGS's line search failed. Ours stop at twice, where
every method ran its whole budget; a pair five to thirteen times as fast would test the regime
in which they saw Newton win. Not run.

**Reproduce:** `just hessian-contrast nonlinearity_{disk_20,pair_20,pair_50,pair_100}` (20–32
minutes each on one cloud thread), then `{edges,top}_pair_{50,100}_{lbfgs,gn,newton}`: from the
top 3.6–3.7 hours each on one thread of noether, from all sides 11.5–15 hours at 50% on noether
and 17.7–21 hours at 100% on gauss, whose $\Delta t$ is 25% shorter.

## 2026-12-24 — The error bars on the survey lit from every side

**Question.** On the disk's top survey (2026-12-23, "Calibrating the Hessian's error bars")
the start's error bars held at 30% and 10% noise and came out too narrow at 3%, along the
directions the data hold nine tenths of, and the entry read that as a matter of how much the
data hold: trust the start's bars up to about 55 degrees of freedom, and linearise at the
posterior's mean beyond. Does that hold on the survey with sources and receivers on all four
sides, whose data hold more degrees of freedom at 30% than the top survey's at 3%?

**Method.** The same study and tests (`studies/posterior_calibration.rs`), its cases
`edges_30`, `edges_10` and `edges_10_map`, run on gauss: 32 forces, 8 a side 50 m inside the
layers, alternately vertical and horizontal; 220 two-component receivers, 56 along the top and
the bottom and 54 down each side; the grid, prior, free region, noise rule and plain misfit of
the top survey, so $N = 774{,}400$ data. The start's approximation took the survey's cap of 768
products (30,017 s on six of gauss's threads), kept 752 eigenpairs and left out a trace of 126,
where the top survey's 384 products left out 0.45. $\sigma^2 c$ is 0.565 and 5.09 at 30% and
10%, the data's degrees of freedom 184.5 and 230.6. Eight draws a level, all kept (the seed
holds the survey, so these truths are not the top survey's, and none falls below the
$v_p/v_s$ floor). `edges_10_map` judges draws 0 to 2 also against an approximation at each
draw's own mean, of 128 products and 112 eigenpairs, as `top_3_map` did. A draw took 4–8
minutes at 30%, 10–14 at 10%, and 90 at the mean, 80 of them for its approximation.

**Results** (the mean square of the $t_i$ by the data's share, with the count and the 95% range
in brackets; then the share of the target's nodes within one standard deviation):

| case | share < 0.1 | 0.1–0.5 | 0.5–0.9 | ≥ 0.9 | $v_p$ | $v_s$ | $\rho$ |
|---|---|---|---|---|---|---|---|
| 30% | 0.97 (4136; 0.96–1.04) | **0.79** (400; 0.86–1.14) | 0.93 (432; 0.87–1.13) | 1.04 (1048; 0.91–1.09) | 0.66 | 0.74 | 0.63 |
| 10% | 0.97 (3848; 0.96–1.04) | **0.62** (288; 0.84–1.16) | **0.71** (400; 0.86–1.14) | 1.00 (1480; 0.93–1.07) | 0.67 | 0.79 | 0.70 |
| 10%, draws 0–2 | 0.99 (1443; 0.93–1.07) | **0.59** (108; 0.73–1.27) | **0.75** (150; 0.77–1.23) | 1.02 (555; 0.88–1.12) | 0.71 | 0.72 | 0.69 |
| the same, at each mean | | | | 0.93 (336; 0.85–1.15) | 1.00 | 1.00 | 1.00 |

The ranks behind the bins, from the start's eigenvalues $\mu$: at 30% the data hold nine
tenths or more of the first 131 directions, half of the first 185, a tenth of the first 235;
at 10%, of the first 185, 235 and 271. Within two standard deviations lie 94–99% of the
target's nodes in every case.

(1) **The best-resolved directions' bars hold from the start, at both levels.** 1.04 at 30%
and 1.00 at 10%, with 184 and 231 degrees of freedom, where the top survey's 105 at 3% gave
1.36. So the number of degrees of freedom is not what decides when the start's linearisation
fails. At each draw's own mean they hold too (0.93, against 1.02 from the start on the same
three draws): here there is no turn to correct. Why the turn that spoilt the top survey at 3%
doesn't show here is untested. Its $\sigma^2 c$ is a quarter of the top survey's at 3% (5.1
against 21), so a turn of the same size mixes in a quarter as much, and data from every side
may hold their best-resolved directions more firmly as the model changes. `start_against_mean`
could measure the turn only over the mean's 112 directions, fewer than the 185 the data hold
nine tenths of, so it wasn't run.

(2) **Between, the bars come out too wide: the errors are smaller than claimed.** At 30% the
directions the data hold a tenth to a half of give 0.79, every draw below 1 (0.52 to 0.91); at
10% both middle bins do, 0.62 and 0.71, every draw below 1 in both (0.40 to 0.89, 0.59 to
0.82). At 10% the errors there are 0.79 and 0.84 times the claimed standard deviation, at 30%
0.89. The further down the spectrum, the further below 1, and at the same claimed curvature
the more so the larger $\sigma^2 c$: the directions with $\mu$ from 0.2 to 1.8 are the 30% case's 0.1–0.5 bin
(0.79) and the 10% case's 0.5–0.9 bin (0.71). That is what curvature missing from the
approximation does. A Nyström approximation is a lower bound on the operator, and along a
direction where it claims $\mu$ and the data hold $\mu + \delta$ the errors' variance is
$(1 + \sigma^2 c\mu)/(1 + \sigma^2 c(\mu + \delta))$ of the claim, which falls as
$\sigma^2 c$ grows. And this approximation does leave curvature out. Its left-out trace times
$\sigma^2 c$ bounds the degrees of freedom it misses at 71 at 30% and 642 at 10%, against at
most 9.5 for the top survey's at 3%. Its eigenvalues fall from 16 at rank 131 to 0.025 at rank
271, the middle bins' span, and come down to its shift, 0.0032, by rank 300, below which they
say little. The approximation at each mean shows the same in excess: 128 products against 231
degrees of freedom and a left-out trace near 15,500 (a bound of 77,000 to 81,000), and every
node's error lies within its claimed standard deviation, the errors 0.12 to 0.24 of it in rms.
Not tested: the exact curvature $u_i^T L^T G L u_i$ along the middle bins' directions against
$\mu_i$, a product each (about 40 s of gauss's time), which would show $\delta$ itself.

(3) **Node by node** the target's share within one standard deviation is 0.63–0.79 against
68.3%. $v_s$'s bars are the widest (rms 0.88 and 0.80 of the claimed standard deviation, 0.74
and 0.79 within one), most at 10%, as the middle bins are; $v_p$'s and $\rho$'s are about
right (0.63 to 0.71).

(4) **The mean fits as much of the noise as the posterior says it can.** The misfit at the
truth exceeds $N$ by 346 on average, within the noise's own scatter ($\pm 1{,}245$), and at the
mean the residual's excess, counted with the data's degrees of freedom, is the same to within
24.

**Decision.** The rule of 2026-12-23 changes. The degrees of freedom don't say when the
start's bars fail: this survey's best-resolved bars hold at 10% with more of them than the top
survey's data held at 3%, where those bars failed because their directions turned. So the test
along the eigenvectors decides when to linearise at the mean, and it should run beside any
posterior quoted. Where the approximation stops short of the
data's curvature ($\sigma^2 c$ times its left-out trace not small against the degrees of
freedom), its bars in the middle of the spectrum come out up to 1.27 times too wide in standard
deviation: conservative, not dangerous, but upper bounds. For paper 2: quote $\sigma^2 c$ times
the left-out trace beside every posterior, and take more products where it isn't small. Still
to run: the exact curvature along the middle directions, and a start approximation of more
products (1,536, about 17 hours on gauss) to see the middle bins come to 1.

**Reproduce.** `just posterior-calibration edges_30` (8 h 20 min for the start's approximation
on six of gauss's threads, kept in `out/posterior-calibration/start-edges-r768/`, then 4–8
minutes a draw), then `edges_10` (10–14 minutes a draw) and
`CALIBRATION_DRAWS=3 just posterior-calibration edges_10_map` (about 90 minutes a draw). The
ranks behind the bins come from the start's `values.bin` with $\sigma^2 c$ from any draw's
`c`.

## 2026-12-24 — The surveys on the cards: error bars under a free surface and under water, every survey in three parametrisations, and noise by level

**Question.** The 2026-12-22 entry on these surveys left the runs that need a card or a day: the posteriors under a
free surface and under water, the blocks and inversions in each parametrisation on the other
surveys, noise at more levels and on the other surveys, and LOH.1 under water. Four questions.
Do the free surface and the water cost the disk its error bars, and do the posterior's
correlations follow the blocks? Do the three parametrisations rank alike on every survey? What
does noise do at each level and on each survey? And what do an ocean-bottom survey's error bars
look like on LOH.1, against the land survey's?

**Method.** The study's code as that entry left it (`0eab992`), built once on gauss into
one binary (sha256 `bf2ef1f7…`) and copied to noether. Three lanes took jobs one at a time:
gauss's card, noether's card and two of gauss's threads, each giving way to other work on the
machines. First, a check: noether's card ran `top_20_lbfgs_impedances` and gave the cloud CPU's
history and models bit for bit (`check_impedances_bits`). The posteriors are the disk study's
(`studies/hessian_posterior.rs`): 384 products of the Gauss–Newton Hessian under a prior of 10%
smoothed over 80 m, at assumed noise of 1, 3, 10, 30 and 100% of each component's rms; LOH.1's
are `loh1_posterior`'s, 768 products under 10% smoothed over 300 m. The noisy inversions take
noise at a level of each component's rms, white in the band, from fixed seeds. Times on a card:
an iteration of L-BFGS 6.5 s from the top, 65 s from every side; a posterior on the disk 1.3 to
1.6 hours (11 and 13.5 s a product); the well surveys' blocks 21 and 24 minutes, every side's
4 hours; LOH.1 under 225 m of water 7.3 hours (34 s a product). A Lamé inversion from every
side took 4 hours on noether's card, a 2% disk under water 47 minutes on two of gauss's threads.

**Results.** *The blocks on the other surveys.* At the start the cards give that entry's conversions
exactly. At the truth, the coupling with density at the disk's centre:

| Survey | $v_s\rho$ | $I_s\rho$ | $\mu\rho$ |
|---|---|---|---|
| every side | 0.607 | −0.802 | −0.285 |
| VSP | 0.628 | −0.804 | −0.275 |
| crosswell | 0.143 | −0.919 | −0.764 |

The 20% disk moves each by at most 0.09, and the order stays: the impedances couple most on
all three, the Lamé parameters least from every side and in the VSP, the velocities least in
the crosswell. Every side's block at the disk's right edge is its block at the top edge, to
four figures in every parametrisation, as a quarter turn takes the survey and the disk into
themselves. Its full block at the centre at the start has negative diagonals in $v_s$ (−0.237
against Gauss–Newton's +0.309) and $\rho$ (−0.075 against +0.130): there the second-order part
outweighs Gauss–Newton's.

*The parametrisations on every survey* (L-BFGS, 200 iterations, 20% disk; $v_p$ error, $v_s$
error and $\rho$ cross-talk within 200 m of the centre):

| Survey | velocities | impedances | Lamé parameters |
|---|---|---|---|
| top | 0.680, 0.715, 0.473 | 0.780, 0.795, 0.382 | 1.236, 1.066, 0.956 |
| top under a free surface | 0.640, 0.640, 0.341 | 0.768, 0.709, 0.340 | 1.253, 1.102, 1.007 |
| seabed | 0.587, 0.694, 0.412 | 0.711, 0.776, 0.385 | 1.286, 1.146, 1.062 |
| every side | 0.233, 0.150, 0.050 | 0.265, 0.160, 0.024 | 0.367, 0.188, 0.592 |

The impedances cost the speeds on every survey ($v_p$ 14–21% worse, $v_s$ 7–12%). They cut
density's cross-talk by 52% from every side, 19% from the top, 7% under water and not at all
under a free surface, and that order isn't their coupling's: from every side they couple with
density more than the velocities do (−0.74 against 0.60) and halve its cross-talk, under water
they hardly couple at all (−0.01 against 0.78) and take 7% off. The 22 Dec entry's reading
from the top, that the cross-talk ranks as the coupling does, holds on that survey alone; with
the free surface's case there, the coupling at the centre at the start doesn't predict the
cross-talk. The Lamé parameters turn away from the truth
on the three reflection surveys (no error ever 2% below the start's), and converge from every
side only slowly: $v_p$ reaches 1.64 at iteration 10 and density's cross-talk 1.30 at 50 before
both fall, the misfit $3.6 \times 10^{-4}$ of the start's where the velocities' is
$2.4 \times 10^{-6}$. That still says more about relative unknowns than about the coupling: the
disk is +204% in $\lambda$.

*A 2% disk* (the velocities, 200 iterations): $v_p$ error 0.748 from the top, 0.634 under a
free surface, 0.723 under water and 0.245 from every side; $v_s$ 0.669, 0.540, 0.732 and 0.179;
density's cross-talk 0.152, 0.152, 0.124 and 0.035, a third to a half of the 20% disk's on the
reflection surveys and 0.7 of it from every side. The weak disk's speeds are no better
recovered than the strong one's in 200 iterations (from the top and under water worse), so
what is left at 20% is not its nonlinearity.

*The posteriors at the start.* At the same assumed noise, the free surface and the water cost
the disk most of what the top survey keeps:

| Level | top | top under a free surface | seabed |
|---|---|---|---|
| largest eigenvalue (whitened) | 2120 | 3.09 | 8.17 |
| degrees of freedom at 1% | 282 | 195 | 221 |
| at 10% | 221 | 111 | 136 |
| at 100% | 144 | 30 | 45 |
| $v_s\rho$ correlation at the disk, 1% | −0.66 | −0.59 | −0.39 |
| at 10% | −0.55 | −0.27 | −0.10 |

The level is a fraction of each component's rms, and that rms is set by different waves: the
direct and reflected waves from the top, the surface waves under a free surface, the water's
reverberations under water. Next to the disk's own signal, 10% is noise of 0.14 of the signal's
rms from the top, 3.6 times it under a free surface and 1.5 times under water (from the noisy
runs' misfits at the truth). The surface's loss is that and no more: the noise's energy grows
630 times against the top's and the largest eigenvalue falls 690 times. Under water it falls
260 times for 110 times the noise: the water costs the disk more than its noise level does.
The posterior's correlation between $v_s$ and $\rho$ is weaker under water at every level
(−0.39 at 1% against the top's −0.66), where the blocks' coupling at the centre is nearly the
top's (0.78 against 0.84): the posterior's correlations are the prior's as much as the data's
wherever the data say little.

*The posteriors at L-BFGS's model after 200 iterations* say how wrong the model still is only
where the survey sees little. From the top the model's error is 30 times the error bar ($z$ rms
29.7 for $v_p$ at 10%), and 10% noise in the data changes nothing (`top_final_n10`: 29.5 and 264
degrees of freedom against 264). Under a free surface $z$ is 2.9 for $v_p$ and 0.9 for $\rho$,
under water 5.7 and 1.5. The error left is the unconverged inversion's, not the noise's, and a
linearised posterior can't see it. At the final models density comes apart in the posterior
($|$correlation$|$ < 0.15). From every side, where 200 iterations do converge, the bars after a
noisy inversion (`edges_final_n10`, 10% noise, 768 products) are the noise-free run's to three
figures: at 10%, 286 degrees of freedom and error bars of 0.0107, 0.0049 and 0.021 in $v_p$,
$v_s$ and $\rho$ at the target, as in the report's `posterior-edges-final`. The model's errors
grew with the noise it fitted, and $z$ with them: 27.6, 44.8 and 7.3 rms against 21.5, 32.3 and
2.4. The bars follow the model, which the noise barely moves, and say nothing of what the model
has fitted. After an inversion that fitted the noise early (`surface_final_n10`, below) they
mean nothing at all ($z$ 23 for $v_p$).

*Noise by level.* From the top, 3, 10 and 30% leave the inversion where it was without noise:
after 200 iterations $v_p$ 0.674, 0.675 and 0.676, $v_s$ 0.715, 0.719 and 0.734, density's
cross-talk 0.472, 0.471 and 0.484 (none: 0.680, 0.715, 0.473), though at 30% the noise is 16%
of the start's misfit and the misfit falls below the truth's at about iteration 100. Every side
at 10% (noise 8.4% of the start's misfit) reaches the truth's misfit by about iteration 20 and
goes on improving: $v_p$ is best at iteration 123 (0.263) and $v_s$ at 98 (0.181), against 0.233
and 0.150 without noise, and after 200 they are 0.290 and 0.212 with density's cross-talk 0.149,
three times the noise-free run's. Under a free surface 10% is 93% of the start's misfit: the
misfit is below the truth's from about iteration 10, $v_p$ best at 41 (0.883), and after 200
iterations the disk is gone under what was fitted ($v_p$ 1.625, $v_s$ 1.681, cross-talk 1.535).
Under water (2026-12-22) the noise was 69% and $v_p$ was best at iteration 141. Every
side at 3% (noise 0.8% of the start's misfit) is the noise-free run: $v_p$ 0.231, $v_s$ 0.153
and cross-talk 0.066 after 200 iterations, still improving. At 30% (45% of the start's misfit)
$v_s$ is best at iteration 30 (0.211) and $v_p$ at 54 (0.298), and from there the model is lost
to the noise: 0.688, 0.477 and 0.401 after 200, while the misfit falls by another 0.1%. So noise
hurts once the inversion has fitted what the target makes, and every iteration after that fits
noise. From every side L-BFGS gets there in 20 to 100 iterations, so 10% costs a little after
iteration 100 and 30% most of the result; from the top 200 iterations don't get there, so even
30% (16% of the start's misfit) changes nothing; under a free surface the target makes less
than a tenth of the misfit and the noise wins from iteration 10. The fraction of the start's
misfit that is noise says how soon; whether 200 iterations have reached it says whether it
matters.

*LOH.1 under 225 m of water* (`loh1_seabed::shallow`, the posterior at the true model): the
land survey's shots and receivers, 29,463 unknowns, a record 0.5 s longer (12.5% more data).
Degrees of freedom at 1, 3, 10, 30 and 100% are 713, 652, 564, 465 and 327, against 617, 539,
450, 358 and 238 on land, 15–37% more. Below the seabed the error bars are about half the land
survey's in the rock's top kilometre (at 10%: $v_p$ 0.39–0.53, $v_s$ 0.52–0.64, $\rho$ 0.48–0.84
of land's, depth for depth below the rock's top) and 0.6–0.8 of them deeper; 30% gives the same.
The correlations follow land's within about 0.1 from 275 m down; at the seabed $v_p$ and $v_s$
correlate positively (+0.15 and +0.30 at 25 and 75 m, land −0.26 and −0.11) and $v_s$ and $\rho$
more strongly (−0.31 against −0.15). The same relative noise is a different noise: on land
vertical forces on the free surface make Rayleigh waves that set each component's rms, as under
the disk's free surface; under water the explosions send P waves alone. Not traced further.
Under 1025 m of water (`loh1_seabed::deep`, a record of 5.5 s, 22% more data than under 225 m;
9.2 hours, 43 s a product) the degrees of freedom are 731, 682, 602, 506 and 368. Depth for
depth below the seabed, $v_p$'s error bars are 0.78–0.86 of the shallow case's from 200 m down,
$v_s$'s 0.89–1.00 and $\rho$'s 0.91–1.07, about what the longer record buys (0.90 for 22% more
data), a little more for $v_p$; the correlations follow the shallow case's within about 0.1,
the $v_s\rho$ correlation at the seabed −0.43. The depth of the water changes the error bars
little; being under water at all halves them.

**Decision.** Compare surveys at noise relative to the target's own signal, not to the record:
at the same fraction of the record's rms the free surface's surface waves and the water's
reverberations make the noise 26 and 11 times the top survey's next to the disk. Report the
fraction of the start's misfit that is noise with every noisy inversion, and stop by a rule,
not a count: an inversion that converges goes on to fit the noise, at 30% from every side from
iteration 30 to 54 on. The impedances buy
less cross-talk with worse speeds on every survey, by amounts their coupling at the start
doesn't predict, and the Lamé parameters need unknowns other than relative changes. A linearised posterior after an unconverged inversion understates the
error by the inversion's own: read error bars at a model only once the inversion has converged.
The bars after a converged noisy inversion are the noise-free one's, so they don't show the
noise it fitted either.

**Reproduce:** from the root, with `POSTERIOR_DEVICE=cuda` for a card: `just surveys <case>`
for `vsp_psf`, `crosswell_psf`, `edges_psf`; `surface_start`, `seabed_start`,
`surface_final`, `seabed_final`, `top_final_n10`, `seabed_final_n10`, `surface_final_n10`,
`edges_final_n10` (`posterior.json`); `<survey>_20_lbfgs_impedances` and `_lame` for `edges`,
`surface`, `seabed`; `surface_2_lbfgs`, `seabed_2_lbfgs`; `top_20_lbfgs_n3`, `_n30`,
`edges_20_lbfgs_n3`, `_n10`, `_n30`, `surface_20_lbfgs_n10`; `just loh1-seabed shallow` and `deep`
(`out/loh1-seabed/<case>/`, profiles by depth as `loh1_posterior`'s). The land survey's numbers
are the report's `posterior-loh1`.

## 2026-12-24 — A long-offset inversion that worked, replicated

**Question.** None of our remedies made the long-offset Marmousi2 survey work (2026-12-13,
"Marmousi2: remedies for cycle skipping at long offsets", and the 2D screen after it). Every
published long-offset success we found used something our runs lacked: time damping from the
first arrivals, a lowest frequency low for its start, and often an offset ladder. Does this
solver and inversion reproduce a published elastic long-offset inversion that worked? If it
does, the Marmousi2 failure belongs to the problem (the soft seabed, the start, the
frequencies); if it doesn't, to us. And does time damping turn our own 2D Marmousi2 around?

**Literature** (a search of 2026-12-24; the Claude Doc "A long-offset FWI case to
replicate" has the candidates and why the others weren't taken). Brossier, Operto & Virieux
invert a 20 × 4.65 km dip section of the SEG/EAGE Overthrust in 2D, elastic, with a free
surface: $v_s = v_p/1.71$, density uniform and known; 199 explosions 25 m deep every 100 m,
198 two-component receivers on the surface; the start the truth smoothed by a 500 m Gaussian
[@brossier2009]. Two frequency groups, 1.7–3.5 and 3.5–7.2 Hz, each through five damping
factors from the first arrivals, 1.5, 1, 0.5, 0.1 and 0.033 per second ($\tau$ 0.67 to
30 s), each once plain and once with a gain growing as offset squared; L-BFGS with five pairs,
a diagonal pseudo-Hessian and a smoothed update, up to 45 iterations a step. Their best ends
at a misfit of 0.146 with model errors of 0.0503 ($v_p$) and 0.0539 ($v_s$). Raw data without
damping didn't converge, and starting at 3.5 Hz left $v_s$ in a local minimum. Virieux and
Operto describe the same groups and damping [@virieux2009]. Petrov & Newman invert elastic
Marmousi-2 (invariant along $y$, $v_s$ below 1000 m/s raised to 1000) from a start growing
linearly with depth ($v_p$ 1500 to 2500, $v_s$ 1000 to 1600 m/s) at 1.5–6 Hz: every offset to
9 km at once stalled at 40% of the misfit, and a ladder of 5, 6.2, 7.5 and 9 km, damped at 3,
2, 1 and 0.5 per second, then once more at 9 km, reached under 4% [@petrov2017].

**Method.**

- *The Overthrust* (`examples/overthrust-elastic`). `make_model.py` cuts SLIM's copy of the
  model [@aminzadeh1997overthrust] along $x$ at $y$ = 10 km (the paper doesn't say where),
  801 × 187 at 25 m without the water, density 1000 kg/m³, and smooths the start by a
  Gaussian of 500 m standard deviation (`extrude --smooth`'s convention; the paper's isn't
  given). `true.toml`: every fourth shot (50, 400 m apart, the same offsets), a 4 Hz Ricker
  (1.7 and 7.2 Hz at about 0.4 of its peak), the 198 receivers of $v_x$ and $v_z$, 20 s (surface
  waves at about 1.2 km/s cross 20 km), $\Delta t$ 1.85 ms, `pml_sponge = 0` (the sponge
  reflects trapped surface waves, LOH.1's note), order 8, with $\Delta t$, `pml_vp_max` and
  `optimised_for` held for truth and start alike. `first_breaks.py` picks the observed first
  breaks and fits one line $t = |x|/v + d$ no more than 0.25 s after any of them, the one
  whose largest lead on a first break is least; `make_configs.py --line v d` then writes
  `start.toml`, ten stages of ten iterations (low-pass to 3.5 Hz, then 7.2 Hz, each through
  the five damping factors as exponential mutes after the line), and `start-undamped.toml`,
  the control (20 iterations to 3.5 Hz, then 10 to 7.2 Hz, nothing damped). `scores.py` gives
  the mean of $|\delta m|/m$, the RMS of $\delta m/m$ and $\lVert\delta m\rVert/\lVert m\rVert$
  inside the layers, by depth band too: the copy of the paper we read garbled its equation 12.
  **What differs from theirs:** our bands hold everything below their corner, theirs a few
  frequencies within it, and nothing here is high-passed, so the control that starts at
  3.5 Hz needs a filter the code lacks and isn't run; damping from one straight line, not
  from each trace's pick; no gain with offset; the illumination as preconditioner, not their
  pseudo-Hessian, and no smoothing of the update; ten iterations a stage, where they allowed
  45; the time domain, not the frequency domain.
- *Marmousi2* (`studies/marmousi2_study.rs`, `long_offset_2d_ladder`). The long-offset survey
  cut to 2D with a 14 s record (9 shots 2 km apart, 641 receivers, offsets to 16 km), Petrov &
  Newman's ladder and damping as stage mutes (a mute that spares the rung's offsets, an
  exponential one after a line fitted to the observed first breaks within the rung, as for
  the Overthrust), three iterations a stage. Four variants: `floored`, theirs as far as they
  say ($v_s$ floored at 1000 m/s and $v_p$ at 1.5 times that where it was slower, their
  linear start below our water, a 3 Hz Ricker for their band, low-pass stages to 1.5, 3 and
  6 Hz on every rung: 15 stages, 45 iterations); `floored-ladder`, the same undamped (as our
  `long-offset-1km-grow` was); `floored-all`, every offset to 9 km at once, undamped, 15
  iterations to each corner (their failure); and `1km`, the ladder and damping alone on our
  own problem (the survey's truth and 1.2 Hz Ricker, the 1 km start, to 1.5 Hz then as
  recorded: 10 stages, 30 iterations). Each prints `region_table` against its own start and
  the RMS relative error by depth band against its truth, so that variants from different
  starts compare.
- *Checked in the cloud.* The Overthrust's plan: 169,099 nodes, 10,811 steps, 5.1 points per
  wavelength, no warnings; a gradient 827 MiB, the inversion 1.24 GiB, `invert --gpu`
  494 MiB a shot. On a stand-in section (speeds growing with depth, the same grid and survey)
  two shots ran at 170 Mcell/s on four cores; the peak $|v|$ fell from $1.0 \times 10^{-7}$ to
  $9.1 \times 10^{-8}$ over the 20 s, so the free surface holds without the sponge; the picker
  kept 396 of 396 picks; and one iteration of each damped band took the misfit to 89% and
  91% of its start, 66 s a gradient shot. An iteration over 50 shots should take about 26
  minutes on gauss's CPU and both cards together, the hundred about 44 hours.
  `the_ladders_stages_mutes_and_lines` holds the ladder's stages, its mutes' weights and its
  line fit; the Marmousi2 files aren't in the cloud, so the study itself hasn't run here.

**Results.** Run on gauss from 2026-12-24: the data and the Marmousi2 variants on its CPU at
nice 10 (ten threads) while the cards finished other threads' work, then the Overthrust's
inversion on both cards and the CPU.

- *The Overthrust's data.* The 50 observed shots took 6.5 minutes on gauss's CPU, 264 Mcell/s
  for this 2D grid, where the cloud's four cores gave 170 and the plan above assumed 120.
  `first_breaks.py` kept 9,682 of 9,900 picks and fitted $t = |x|/4140\ \text{m/s} + 0.335$ s.
  The first breaks lie up to 0.25 s before the line at short and the longest offsets, and
  after it from 4 to 16 km, by 0.12–0.22 s at the median from 6 to 12 km and 1.37 s at worst,
  where the first stage's $\tau$ of 0.67 s keeps 0.13 of the arrival: a straight line is a
  coarse stand-in for the paper's picks. The start is 9.6% from the truth (RMS of
  $\delta m/m$).
- *The Overthrust's inversion* (`start.toml`, 2026-12-25 23:40 to 2026-12-26 08:50 UTC:
  9 h 10 min). `invert --gpu --cpu` with gauss's and noether's GTX 1080s and gauss's CPU, built
  from 75de070 with another thread's c6d6cfa (a source's terms added a GPU thread per target,
  the same bits); the library's six real-card tests passed on both cards before it began. A
  gradient shot took 12.1–13.1 s on either card and 50–54 s on the CPU, so a round of 50 shots
  went 23, 22 and 5 and took about 270 s. An iteration averaged 330 s, about 630 s where a
  stage began (the new misfit's gradient, then a trial by forward runs): 9 h against the
  44 hours estimated above. 93 of the 100 iterations took the full step at the first trial, the
  other seven two or three trials. Each stage measures its misfit under its own corner and
  damping, so the misfits compare only within a stage:

  | stage | corner | damping (1/s) | misfit, start → end |
  |---|---|---|---|
  | 1 | 3.5 Hz | 1.5 | 10.68 → 1.350 (12.6%) |
  | 2 | 3.5 Hz | 1 | 1.943 → 0.546 (28.1%) |
  | 3 | 3.5 Hz | 0.5 | 0.853 → 0.439 (51.5%) |
  | 4 | 3.5 Hz | 0.1 | 0.789 → 0.497 (63.0%) |
  | 5 | 3.5 Hz | 0.033 | 0.541 → 0.441 (81.5%) |
  | 6 | 7.2 Hz | 1.5 | 1.474 → 0.375 (25.4%) |
  | 7 | 7.2 Hz | 1 | 0.488 → 0.221 (45.2%) |
  | 8 | 7.2 Hz | 0.5 | 0.362 → 0.251 (69.5%) |
  | 9 | 7.2 Hz | 0.1 | 0.553 → 0.379 (68.6%) |
  | 10 | 7.2 Hz | 0.033 | 0.425 → 0.331 (77.7%) |

  The model's error against the truth (`scores.py`, inside the layers):

  | | start | iteration 50 (3.5 Hz done) | iteration 100 |
  |---|---|---|---|
  | $v_p$: mean of $\lvert\delta m\rvert/m$, RMS of $\delta m/m$ | 0.0806, 0.0964 | 0.0725, 0.0869 | 0.0637, 0.0780 |
  | $v_s$: the same | 0.0806, 0.0964 | 0.0582, 0.0713 | 0.0473, 0.0601 |
  | $v_p$ RMS at 0–1.5, 1.5–3, 3–4.675 km | 0.113, 0.107, 0.066 | 0.091, 0.102, 0.065 | 0.072, 0.097, 0.063 |
  | $v_s$ RMS at the same depths | 0.113, 0.107, 0.066 | 0.061, 0.092, 0.058 | 0.046, 0.078, 0.053 |

  **It worked as theirs did, in kind:** every stage lowered its misfit, none turned the model
  away, and every depth band ended nearer the truth for both speeds, from a start 9.6% off.
  Brossier et al.'s best ended at 0.0503 ($v_p$) and 0.0539 ($v_s$). On the mean of
  $\lvert\delta m\rvert/m$ our $v_s$ is below theirs and our $v_p$ above; on the RMS both are
  above. The copy we read garbled their equation 12, and we have no start error of theirs to
  set beside ours. **$v_s$ is recovered better than $v_p$, and $v_p$ barely moves below
  1.5 km** (0.107 to 0.097 at 1.5–3 km, 0.066 to 0.063 below), most likely because surface
  waves dominate these records and see $v_s$ near the top (not measured). Of what differs from
  the paper, its gain growing as offset squared weights the diving waves that reach $v_p$ at
  depth, and its stages ran up to 45 iterations against our ten. Our last stage still cut its
  misfit by 1.6–4.2 points of its start in each of its last three iterations, and both errors
  were still falling, if slowly, at iteration 100. Which difference holds $v_p$ back is
  untested.
- *Marmousi2 in 2D* (each variant 3.1–5.0 hours on gauss's CPU). The error ratio against each
  variant's own start, by depth band (500–750, 750–1000, 1000–1500, 1500–2500 and
  2500–3125 m), over the whole section:

  | variant | $v_p$ | $v_s$ |
  |---|---|---|
  | `floored` (ladder, damped) | 0.490, 0.423, 0.708, 1.031, 1.011 | 0.412, 0.724, 0.855, 1.020, 1.021 |
  | `floored-ladder` (ladder, undamped) | 0.666, 0.540, 0.882, 1.021, 1.009 | 0.546, 0.740, 0.996, 1.059, 1.044 |
  | `floored-all` (every offset, undamped) | 0.572, 0.429, 0.646, 1.030, 1.018 | 0.550, 0.808, 1.062, 1.102, 1.096 |
  | `1km` (ladder, damped, our problem) | 0.557, 0.601, 0.716, 1.106, 1.025 | 0.848, 0.978, 1.061, 1.007, 1.029 |

  The three floored variants start from the same model, RMS relative error 0.083, 0.108,
  0.149, 0.291 and 0.367 in $v_p$ by band, 0.106, 0.148, 0.207, 0.247 and 0.295 in $v_s$;
  `floored` ends at 0.044, 0.050, 0.100, 0.303, 0.374 and 0.044, 0.107, 0.175, 0.245, 0.299.
  **The damping does most of the work, not the ladder:** the damped ladder has the least
  $v_s$ error at every depth and the least $v_p$ error above 750 m, and the same ladder
  undamped is worse than it everywhere above 1500 m. **Petrov & Newman's failure doesn't
  happen here:** every offset at once made the west's top worse in its first stage ($v_p$ 2.38
  times the start's error at 500–750 m, as its misfit fell to 44% of the start's, about where
  theirs stalled) but recovered (0.955 there at the end), and its $v_p$ at 750–1500 m matches
  the damped ladder's; its $v_s$ ends worst of the three below 750 m. **No variant improves
  anything below 1500 m**: the ratios stay at or above 1, the cosines with the true update
  mostly negative. From our own 1 km start the ladder and damping don't cycle-skip, where
  every offset with L2 did ($v_p$ 1.299, 1.192, 1.181 in the 2D screen), but they do no
  better than near offsets alone (0.581, 0.599, 0.685) and worse than a traveltime stage
  first (0.370, 0.380, 0.483) or a start from tomography (0.374, 0.305, 0.409); those were
  20 iterations with a 7 s record, which the 14 s rerun left a little worse, so the
  comparison is rough. $v_s$ barely moves and turns away at 1000–1500 m (1.061, cosine
  −0.31). So time damping alone doesn't turn our long-offset Marmousi2 around: where the
  start is far off, the deep part isn't reached at all, and $v_s$ under the soft seabed still
  goes its own way.

**Decision.** The solver and the inversion reproduce a published elastic long-offset
inversion in kind, so the long-offset Marmousi2 failure is most likely the problem's (its
soft seabed, a start far off), not the code's. Time damping from the first arrivals is the
remedy to try first on long offsets; an offset ladder adds little to it. Not run then: the
undamped control (`start-undamped.toml`, 30 iterations, about 3 hours on the cards at this
pace), which would show whether this problem, like the paper's, needs the damping (run
since: the entry of 2026-12-27, "The Overthrust without time damping"); and a
gain with offset (not in the code) and longer stages, which would test the gap in $v_p$ at
depth.

**Reproduce:** `examples/overthrust-l2/fetch.sh`, `python3
examples/overthrust-elastic/make_model.py` (numpy, h5py), `vibe-rations run --shots
examples/overthrust-elastic/true.toml --out out/overthrust-elastic/observed`, `python3
examples/overthrust-elastic/first_breaks.py`, `python3
examples/overthrust-elastic/make_configs.py --line <v> <d>` as it prints, `vibe-rations invert --gpu --cpu --worker "ssh <host> vibe-rations worker --gpu"
examples/overthrust-elastic/start.toml` (a watcher copying each iteration's `vp.npy` and
`vs.npy` for `scores.py`, since `invert` keeps only the latest). Marmousi2: `just marmousi2`,
then `LADDER=<variants> just marmousi2-study long_offset_2d_ladder`
(`LONG_OFFSET_2D_DEVICE=cuda` for a card).

## 2026-12-25 — GO_3D_OBS: the elastic stand-in's first inversion, its steps capped at the OBS

**Question.** From the start smoothed over 2 km, does L2 recover the GO_3D_OBS line's $v_p$
and $v_s$ from its 29 OBS (2026-12-22, "GO_3D_OBS: an ocean-bottom line to stand in for field
data"), and what does an inversion cost on the two cards?

**Method.** `examples/go_3d_obs/elastic.toml` (`50m-smooth/`, 3501 × 601 nodes at 50 m,
3,607,836 unknowns) against the traces `elastic-true.toml` records (`run --shots --gpu` on
gauss's card: 48 s stepping a shot at about 1,000 Mcell/s, 37 minutes for the 29 with their
files). `invert --gpu --worker "ssh noether … worker --gpu"`, each card taking the next shot
when free; $v_p$ and $v_s$ free below 1900 m, $\rho$ held; 10 iterations of L2 on the traces
as recorded (a 0.8 Hz Ricker, up to 2 Hz); the illumination's preconditioner (water level
$10^{-3}$); `initial_step` 0.02, `max_step` 0.1, five pairs. The build was main at 71efcb5
with the long-offset thread's change to the `inject` kernel (c6d6cfa, a GPU thread per
target where one thread added every term; not on main yet): the adjoint's 856 pressure
residuals are 12,840 terms a step, which one thread would have added in about 10 ms against a
2 ms step. The model was then set against the truth by depth below the seabed
(`examples/go_3d_obs/compare_depth.py`): outside the absorbing layers and below 1900 m, each
band's rms relative error of the start and of the result, their ratio, and the cosine between
the update and the true update, both relative to the start.

**Results.** *Memory.* Replaying checkpoints, the first shot ran out of a card's memory as it
allocated a padded field of 8.5 MB: the plan was 7.05 GiB of the card's 8, 6.8 GB of it a
segment's 795 copies of one field (cause not traced). Rebuilt from the band (`reconstruct =
true`, now in the example) the plan is 766 MiB and the card held 968, the rest the driver's
context; the inversion counted 4.7 GiB at its peak (5.5 GB resident on gauss), noether's
worker 2.2 GB. *Time.* 14.5 hours for the
start's gradient and 10 iterations (52,371 s; 1,799 forward runs' work at 1,668 Mcell/s for
the two cards). A round of gradients took 77–78 minutes, gauss's card 324–331 s a shot for 14
of them and noether's 305–319 s for 15: gauss's host was shared with another thread's CPU
lane. Every step was taken whole at its first trial, so iterations 2 to 10 were one gradient
round each; the first, a stage's first, tried its guess with a round of forward runs (870 s).
*Misfit*: 99.7, 97.6, 94.9, 91.5, 87.0, 81.2, 77.7, 75.8, 74.4 and 73.5% of the start's.
*The model barely moved*:

| Below the seabed | $v_p$ start | $v_p$ ratio | $v_p$ cosine | $v_s$ start | $v_s$ ratio | $v_s$ cosine |
|---|---|---|---|---|---|---|
| 0–250 m | 0.614 | 0.995 | +0.19 | 1.277 | 1.001 | −0.10 |
| 250–500 m | 0.438 | 0.995 | +0.56 | 0.977 | 0.999 | +0.04 |
| 500–1000 m | 0.344 | 0.997 | +0.41 | 0.727 | 0.994 | +0.33 |
| 1000–2000 m | 0.180 | 1.001 | −0.05 | 0.312 | 0.990 | +0.44 |
| 2000–4000 m | 0.083 | 1.002 | −0.21 | 0.127 | 0.997 | +0.05 |
| 4000–8000 m | 0.055 | 1.003 | −0.23 | 0.068 | 1.002 | −0.11 |
| 8–16 km | 0.045 | 1.001 | −0.11 | 0.059 | 0.998 | +0.13 |
| 16 km on | 0.024 | 1.001 | −0.17 | 0.028 | 1.000 | −0.06 |
| All rock | 0.106 | 0.997 | +0.09 | 0.209 | 0.997 | +0.16 |

"Start" is the start's rms relative error, "ratio" the result's over the start's. The start's
error is under the seabed, where the smoothing gives the slow sediments the speeds of the rock
below: the true update averages −33% in $v_p$ and −51% in $v_s$ over the first 250 m. The
update points the right way in $v_p$ down to 1 km and in $v_s$ from 500 m to 2 km, but moves
the model by 0.03–0.05% on average; 0.1% of the nodes moved by more than 1% in $v_p$, 1.0% in
$v_s$. *The steps were capped.* `max_step` holds a step's largest change to 0.1 of a value's
start, and `largest_change` reports it relative to the value as it stood: iterations 2 to 5
gave 0.098, 0.089, 0.082 and 0.076, a node rising by 0.1 of its start a step from +2%
($0.1/1.02$ to $0.1/1.32$), and 7 to 10 gave 0.116 to 0.165, which a node falling by 0.1 of
its start a step towards half of it fits. The nodes that moved most are at the OBS: the water's $v_p$
at the OBS at 141 km rose from 1491 to 2378 m/s, the true 1491 (`fixed_above` is a depth, and
the water reaches 2–8 km down: 4.4% of the water's nodes moved by more than 1%); the rock 50 m
under the OBS at 165 km went from 3993 to 2018 m/s (true 2093) and its $v_s$ from 2173 to 1427
(true 671); and under the OBS at 147 km $v_s$ rose from 1974 to 2118 m/s, where the truth is
643.

**Decision.** The run is a failure mode, kept as one: a misfit that fell by a quarter while the
model stayed where it began, because the step's scale was set by a few nodes at the OBS, where
the gradient grows without bound, and the other 3.6 million moved by what was left. Two
options, off by default: `[inversion] fixed_fluids` holds every node where the start is fluid,
whatever the seabed's depth, and `source_taper = r` multiplies the preconditioner by
$\sin^2(\pi d / 2r)$ within $r$ of each source, a change of variables as `scale`'s factors are
(the inversion's unit tests hold both, and the memory plan counts the preconditioner a taper
alone makes). The rerun holds the water and tapers over 1 km, with the start as it is (the
coordinator's pick, 25 Dec), on the cards after the long-offset threads' runs. Not known yet:
whether a capped step was all that held the model, or whether the sediments' S waves, twice
too fast in the start, skip cycles once the step is free.

**Reproduce.** `just go-3d-obs`; `vibe-rations run --shots --gpu examples/go_3d_obs/elastic-true.toml`
(its traces into `out/go_3d_obs/elastic-observed`); `vibe-rations invert --gpu --worker "ssh
noether vibe-rations worker --gpu" examples/go_3d_obs/elastic.toml` without the two new
options; then `python3 -I examples/go_3d_obs/compare_depth.py examples/go_3d_obs/50m
examples/go_3d_obs/50m-smooth out/go_3d_obs/elastic 3501 601 50 20 1900`.

## 2026-12-27 — GO_3D_OBS: the second inversion, the water held and the update tapered at the OBS

**Question.** With the water held and the update tapered to nothing within 1 km of each OBS
(2026-12-25, "GO_3D_OBS: the elastic stand-in's first inversion, its steps capped at the OBS"),
does the update reach the rock, and does it bring the model towards the truth?

**Method.** As the first run, with `fixed_fluids = true` and `source_taper = 1000.0` in
`examples/go_3d_obs/elastic.toml`, on main at 1dc5d63 with the same `inject` change (c6d6cfa)
cherry-picked; the cards' tests passed on both machines before it started. The model was set
against the truth by depth after the second iteration (a copy taken between writes) and at the
end, with `examples/go_3d_obs/compare_depth.py` as before.

**Results.** *The water is held*: 3,457,026 unknowns, 150,810 fewer, and no water node moved.
*Time and memory* as the first run: 14.6 hours (52,417 s, 1,667 Mcell/s for the two cards), a
shot of the first gradient round 324–330 s on gauss's card and 305–320 s on noether's, 5.0 GB
at the inversion's peak. Every step was taken whole at its first trial. *Misfit*: 98.7, 92.7,
87.9, 86.1, 85.0, 84.3, 83.7, 83.2, 82.8 and 82.4% of the start's, where the first run reached
73.5%: most likely what the first fitted at the OBS and in the water, no longer free. *The
update reaches the rock*: 60.9% of the rock's nodes moved by more than 1% in $v_p$ and 48.4% in
$v_s$ (11.6% and 13.2% after two iterations; 0.1% and 1.0% after the first run's ten). By depth
below the seabed:

| Below the seabed | $v_p$ start | $v_p$ ratio, run 1 | $v_p$ ratio | $v_p$ cosine | $v_s$ start | $v_s$ ratio, run 1 | $v_s$ ratio | $v_s$ cosine |
|---|---|---|---|---|---|---|---|---|
| 0–250 m | 0.614 | 0.995 | 0.970 | +0.30 | 1.277 | 1.001 | 0.997 | +0.00 |
| 250–500 m | 0.438 | 0.995 | 0.961 | +0.62 | 0.977 | 0.999 | 0.996 | +0.03 |
| 500–1000 m | 0.344 | 0.997 | 0.974 | +0.44 | 0.727 | 0.994 | 0.989 | +0.18 |
| 1000–2000 m | 0.180 | 1.001 | 1.031 | −0.33 | 0.312 | 0.990 | 0.951 | +0.32 |
| 2000–4000 m | 0.083 | 1.002 | 1.045 | −0.23 | 0.127 | 0.997 | 1.017 | −0.02 |
| 4000–8000 m | 0.055 | 1.003 | 1.186 | −0.29 | 0.068 | 1.002 | 1.070 | −0.07 |
| 8–16 km | 0.045 | 1.001 | 1.128 | −0.12 | 0.059 | 0.998 | 0.987 | +0.11 |
| 16 km on | 0.024 | 1.001 | 1.234 | −0.17 | 0.028 | 1.000 | 1.079 | −0.08 |
| All rock | 0.106 | 0.997 | 1.006 | −0.05 | 0.209 | 0.997 | 0.993 | +0.09 |

The cosines are this run's. Where the first run's update pointed the right way, this one moves
the model there: $v_p$ down to 1 km below the seabed, 2.6–3.9% closer to the truth, and $v_s$
from 1 to 2 km, 4.9% closer. Below 1 km $v_p$ moves the wrong way (cosines −0.12 to −0.33), and
further than it gains above: its error grows by 3–23% in each band, and over the rock $v_p$
ends 0.6% further from the truth than it began. After two iterations the deep bands were
already 0.9–5.8% worse, so this is the update's direction from the start, not a late drift. The
first 500 m of $v_s$, twice too fast in the start (the true update averages −51% over the first
250 m), barely move (cosines 0.00 and +0.03). *One node set the step again.* From the third
iteration `largest_change` was 0.109, 0.123, 0.140, 0.163, 0.187, 0.214, 0.250 and 0.294, each
$0.1/(1 + x)$ for a value at $1 + x$ of its start, from 0.92 down to 0.34: `max_step` at every
step, taken by one node falling towards zero. The result's smallest values are that node, 50 m
under the seabed at 156.55 km, 2.45 km from the nearest OBS, so outside the taper: its $v_p$
went from 4266 to 743 m/s (the truth 2084) and its $v_s$ from 2368 to 525 (the truth 665), to
$v_p/v_s = \sqrt 2$, where the bounds hold $\lambda \ge 0$. Two other nodes moved far the wrong
way: $v_p$ 50 m under the seabed at 85.4 km from 3761 to 5054 m/s (the truth 2410), and $v_s$
500 m under it at 123.6 km, 0.6 km from an OBS, from 2047 to 2483 (the truth 1173).

**Decision.** Holding the water and tapering at the OBS did what they were for: the step no
longer goes to the OBS and the water, and the update reaches the rock, where it moves the
shallow $v_p$ and the $v_s$ at 1–2 km towards the truth. The run is still a failure mode, and a
second one: the deep $v_p$ goes the wrong way, and a single node under the seabed, outside any
taper, set every step's size from the third iteration while it fell through the truth to
$\lambda = 0$. Not tested: whether the deep $v_p$ is slowed to make up for the sediments, too
fast in the start, that the update can't yet reach (the traveltimes of waves diving below
them), or is the cross-talk of $v_s$; and whether a first stage on traveltimes, or a start that
keeps the slow sediments, would let L2 follow. What comes next is the maintainer's choice.

**Reproduce.** As the first run, with `examples/go_3d_obs/elastic.toml` as it is on main
(`fixed_fluids`, `source_taper`).

## 2026-12-27 — The Overthrust without time damping

**Question.** Brossier et al.'s inversion of the Overthrust didn't converge on raw data
without time damping [@brossier2009], and ours with the damping worked in kind (2026-12-24,
"A long-offset inversion that worked, replicated"). Does ours need the damping too, or does
the plain L2 misfit get there in this solver's hands?

**Method.** `examples/overthrust-elastic/start-undamped.toml`, written beside `start.toml` by
`make_configs.py`: the same start, survey, operator and preconditioner, low-passed to 3.5 Hz
for 20 iterations and then to 7.2 Hz for 10, with no mute. 30 iterations, the damped run's
first 30 being its first three stages, all at 3.5 Hz. `scores.py` scores every iteration of
both runs. Like the damped run, our bands hold everything below their corner, the
frequencies under 1.7 Hz too, where the paper's groups hold a few frequencies from 1.7 Hz up.

**Results.** Run on gauss 2026-12-27 from 13:22 to 16:34 UTC (3 h 12 min, 11,500 s) with
`invert --gpu` on both GTX 1080s, noether's as a worker, gauss's CPU not taking shots. It was
the damped run's binary (75de070 with c6d6cfa), and the library's six real-card tests passed
on both cards before it. A gradient shot took 13.9–14.3 s on gauss's card and 12.4–13.3 s on
noether's, so an iteration took 383 s. 29 of the 30 iterations took the full step at the
first trial; the 19th took 0.41 of it after two.

| stage | corner | misfit, start → end |
|---|---|---|
| 1 | 3.5 Hz, undamped | 59.91 → 2.880 (4.8%) |
| 2 | 7.2 Hz, undamped | 17.35 → 5.751 (33.1%) |

The misfits compare only within a stage, and not with the damped run's, whose mutes differ.
The model's error against the truth, both runs from the same start (mean of
$\lvert\delta m\rvert/m$ and RMS of $\delta m/m$ over the model, RMS by depth band at 0–1.5,
1.5–3 and 3–4.675 km):

| | $v_p$ mean, RMS | $v_s$ mean, RMS | $v_p$ RMS by depth | $v_s$ RMS by depth |
|---|---|---|---|---|
| start | 0.0806, 0.0964 | 0.0806, 0.0964 | 0.1127, 0.1072, 0.0656 | 0.1127, 0.1072, 0.0656 |
| undamped, iteration 10 | 0.0800, 0.0958 | 0.0762, 0.0916 | 0.1112, 0.1069, 0.0656 | 0.1031, 0.1036, 0.0653 |
| damped, iteration 10 | 0.0784, 0.0938 | 0.0770, 0.0928 | 0.1065, 0.1062, 0.0656 | 0.1029, 0.1069, 0.0656 |
| undamped, iteration 20 | 0.0793, 0.0949 | 0.0715, 0.0861 | 0.1092, 0.1065, 0.0656 | 0.0913, 0.1010, 0.0638 |
| damped, iteration 20 | 0.0748, 0.0896 | 0.0701, 0.0835 | 0.0969, 0.1041, 0.0656 | 0.0778, 0.1046, 0.0652 |
| undamped, iteration 30 (end) | 0.0786, 0.0941 | 0.0704, 0.0843 | 0.1074, 0.1061, 0.0656 | 0.0885, 0.0990, 0.0634 |
| damped, iteration 30 | 0.0734, 0.0879 | 0.0641, 0.0775 | 0.0933, 0.1028, 0.0654 | 0.0671, 0.0983, 0.0638 |
| damped, iteration 100 (end) | 0.0637, 0.0780 | 0.0473, 0.0601 | 0.0716, 0.0973, 0.0626 | 0.0455, 0.0775, 0.0532 |

- **Without the damping it didn't fail as theirs did, but it moved slowly.** No band ended
  worse than the start, and every stage lowered its misfit. But after 30 iterations its $v_p$
  is where the damped run's was after 10 (RMS 0.0941 against 0.0938), and its $v_s$ about
  where the damped run's was after 20 (0.0843 against 0.0835). At 30 iterations each the
  damped run had cut the RMS error 3.7 times as far in $v_p$ (0.0085 against 0.0023) and 1.6
  times as far in $v_s$ (0.0189 against 0.0121).
- **Its first iterations made $v_s$ worse.** After the second iteration its $v_s$ RMS rose,
  from 0.0962 to 0.0968 at the fourth, and from 0.1121 to 0.1143 in the top 1.5 km, while
  the misfit fell to 40% of its start; from the fifth it turned and fell.
- **The gap is in the top 1.5 km.** There the damped run is ahead in $v_p$ from the tenth
  iteration and in $v_s$ from the twentieth. Deeper the two are close: at 1.5–3 km the
  undamped $v_s$ was ahead at iteration 20 (0.1010 against 0.1046), most likely because its
  records keep the later arrivals that the damping cuts, and the damped run caught up by 30
  (0.0983 against 0.0990). Below 3 km neither run
  moves $v_p$ in 30 iterations.
- **The misfit says little about the model.** The first stage cut its misfit to 4.8% of its
  start while $v_s$'s RMS error fell by 11% and $v_p$'s by 1.6%. The second stage, at
  7.2 Hz, cut its misfit to a third and moved the model less still: its first two iterations
  moved no score by more than 0.0001.

**Decision.** In our setting the damping isn't needed for the inversion to go the right way,
but it makes each iteration count several times over, most of all for $v_p$. So time damping
from the first arrivals stays the first remedy for long offsets, as the entry of 2026-12-24
decided. That the plain misfit didn't fail here, where it did for Brossier et al., most
likely owes to our bands' frequencies below 1.7 Hz (untested): a control that starts at
1.7 Hz needs a high-pass the code lacks. Still untested: a gain with offset and longer
stages, for $v_p$ at depth.

**Reproduce:** as the entry of 2026-12-24, then `vibe-rations invert --gpu --worker "ssh
<host> vibe-rations worker --gpu" examples/overthrust-elastic/start-undamped.toml` (with the
same watcher copying each iteration's `vp.npy` and `vs.npy`), and `python3
examples/overthrust-elastic/scores.py out/overthrust-elastic/start-undamped`.

## 2026-12-28 — What long offsets add to the Hessian

**Question.** From the 1 km start, L-BFGS was led astray by the far offsets of the long-offset
Marmousi2 survey (2026-12-11 and 2026-12-13): their first arrivals lie more than half a period
off. At the true model nothing is a cycle off, so the Gauss–Newton Hessian there says what the
data hold. Do offsets to 16 km narrow the linearised posterior's error bars beyond what 4.5 km
gives? And do they loosen the coupling between the parameters, which on the disk the survey
set (vs–ρ 0.84 from the top, 0.09 crosswell)?

**Method.** `studies/long_offset_posterior.rs`. The survey is
`examples/marmousi2/long-offset-true.toml` cut to 2D as `marmousi2_study` cuts it: 681 × 141
nodes at 25 m, nine explosions 2 km apart in the water, 641 receivers of $v_x$ and $v_z$ on
the seafloor's first solid nodes, a 1.2 Hz Ricker, 14 s (a diving S wave needs about 12 s to
cross 16 km). `all` keeps every offset; `near` mutes whole traces beyond 4.5 km, tapered over
350 m. The unknowns are $v_p$, $v_s$ and $\rho$, relative, at the 68,145 nodes below 500 m
outside the layers: 204,435 of them. The misfit is the plain L2 one with one absolute noise
for both surveys, η times the whole survey's clean rms, so the far traces only add data;
$\sigma^2 c$ is 2.59 at η = 100% and 28.8 at 30%. The prior is `section_posterior`'s, σ = 0.1
smoothed over 250 m. Three steps:

- the Gauss–Newton blocks between the three parameters' bumps at nine points ($x$ = 4.5, 8.5
  and 12.5 km; $z$ = 750, 1500 and 2500 m), three products a point;
- a randomised Nyström approximation of each survey's prior-whitened Hessian, 768 products
  drawn from one seed for both, 752 eigenpairs kept;
- the posterior at the nine points exactly, at 100% and 30%: conjugate gradients on
  $(I + \sigma^2 c A)x = L^T e$, preconditioned by $(I + \sigma^2 c \hat A)^{-1}$. At every
  step the variance is bounded below by Gauss's quadrature [@hestenes1952; @strakos2002;
  @strakos2005] and above by Gauss–Radau's [@meurant2013; @meurant2019], with
  $\mu = 1 - 2\sigma^2 c \nu$ from the approximation's shift $\nu$. A solve stops when the gap
  is 1% of the lower bound.

The products ran in units claimed across gauss's CPU and both GTX 1080s from 25 to 28
December. A product took 66–79 s on a card and 210–270 s on six of gauss's threads. Before
two fixes on the host's side it took more than 9 minutes on a card (the note "A card waits on
its host where a survey has many receivers").

**Results.**

(1) **The blocks: 1.5–2.1 times the curvature, the coupling barely moved.** Every offset's
diagonal over the near offsets' has medians of 2.1 for $v_p$ and 1.5 for $v_s$ and $\rho$
(1.1–3.1). It is least at the deep western point (1.1–1.2). The normalised couplings move by
0.06 at most, and $|v_p$–$\rho|$ falls at eight points of nine.

(2) **The spectra: 1.6–1.9 times, and both surveys rank-limited at 752 directions.** Every
offset's eigenvalues over the near ones' are 1.57 at rank 1, 1.8–1.9 from rank 30 to 200 and
1.65 from 400 to 752. $\lambda_{752}$ is 3.90 and 2.35. Times $\sigma^2 c$ that is 112 and 68
at 30%, and 10.1 and 6.1 at 100%, so every kept direction is resolved at every noise level and
the approximation's bars are its rank's. The pilot's 176 directions gave bars that were the
same at 10, 30 and 100%; 752 made them three to four times narrower again. Extrapolated, the
spectra put the resolved directions at 1,200–2,400 at 100% and 2,200–8,000 at 30%.

(3) **The exact bars are 2–10 times narrower than the approximation's.** Every solve
converged (variance gaps 6.3e-3 to 1.0e-2), in 12–13 steps with every offset and 10 near at
100%, and 38–44 and 30–34 at 30%. At 30%, as the posterior's standard deviation over the
prior's, the range over the three $x$:

| depth | all $v_p$ / $v_s$ / $\rho$ | near $v_p$ / $v_s$ / $\rho$ | approximation over exact, all | near |
|---|---|---|---|---|
| 750 m | 0.013–0.017 / 0.008–0.015 / 0.029–0.051 | 0.016–0.024 / 0.010–0.018 / 0.036–0.069 | 6.2–7.6 / 6.4–7.7 / 8.8–9.2 | 5.1–6.2 / 5.2–6.2 / 6.9–7.2 |
| 1500 m | 0.018–0.023 / 0.014–0.017 / 0.057–0.085 | 0.023–0.029 / 0.019–0.021 / 0.075–0.118 | 6.1–6.6 / 6.3–7.3 / 8.7–10.2 | 5.3–5.5 / 5.1–5.8 / 6.4–7.9 |
| 2500 m | 0.042–0.060 / 0.026–0.041 / 0.046–0.058 | 0.050–0.069 / 0.031–0.050 / 0.061–0.072 | 5.2–5.4 / 5.6–6.2 / 7.5–8.7 | 4.3–4.7 / 5.0–5.2 / 5.8–7.1 |

At 100% the approximation's bars are 2.3–3.3 times the exact ones with every offset and
2.0–2.6 times near. From 100% to 30% the exact bars shrink 2.2–3.1 times, against the 3.3 of
bars the data alone set, so the prior still has a say at these points. The survey with every
offset is overstated more, as more of its curvature lies past rank 752.

(4) **Long offsets narrow the exact bars by about a fifth.** Every offset's bars over the
near ones' are 0.71–0.91, with means of 0.80, 0.79 and 0.76 for $v_p$, $v_s$ and $\rho$ at
30% (0.80, 0.79, 0.78 at 100%). By depth at 30%, $v_p$ 0.71–0.78, 0.74–0.83 and 0.84–0.90;
$v_s$ 0.79–0.83, 0.74–0.78 and 0.74–0.84; $\rho$ 0.74–0.82, 0.72–0.77 and 0.75–0.80. Bars set
by 1.6–1.9 times the curvature alone would be 0.73–0.79, and they are, except for $v_p$ at
2.5 km. The approximation put the ratio at 0.82–1.09 (means 0.93–0.98), with some bars wider
with the long offsets: the rank, not the data.

(5) **The correlations hardly move.** No exact correlation moves by more than 0.053 with the
long offsets, and most move by 0.01–0.03. $v_p$–$\rho$ is −0.15 to −0.52: −0.39 to −0.52 at
750 m and −0.15 to −0.29 at 1.5 km. $v_s$–$\rho$ is +0.07 to +0.15 in the top 1.5 km and
negative at 2.5 km: −0.22, −0.20 and −0.38 at 30% with every offset (−0.04 to −0.19 at 100%),
where the approximation has +0.05, −0.01 and −0.14. $v_p$–$v_s$ is −0.13 to +0.39, positive
at 2.5 km. The approximation's $v_p$–$\rho$ is off by up to 0.15. The deep correlations
strengthen as the noise falls; the shallow ones hardly change.

The exact solves took 2,648 products in 18 units, 60.8 unit-hours: a unit at 100% took 4.1 h
on gauss's CPU or 1.25–1.3 h on a card, one at 30% 4.1–4.3 h on a card.

**Decision.** On this survey, at the true model, long offsets narrow the linearised
posterior's bars by about a fifth and leave the trade-offs between $v_p$, $v_s$ and $\rho$ as
they are. What they add is curvature, not decoupling. Whether an inversion can reach that
curvature from a start is the cycle skipping's question (2026-12-13), not the Hessian's.

Don't compare surveys by low-rank posteriors short of their data. At 752 directions both
surveys were rank-limited, and the approximation put the long offsets' gain at 2–7%, and
widened some bars, where it is 20%. It also missed the deep $v_s$–$\rho$ correlation. Quote
$\sigma^2 c \lambda_k$ at the last kept direction beside such bars. Where it is large, take
the bars at points by deflated CG: 70 products a point at 100% and 220 at 30%, both surveys'
three parameters at once.

Still open: the posterior at the start or at L-BFGS's model, where the far offsets are a cycle
off; other priors; 3D.

**Reproduce.** With `just marmousi2`'s files, run `just long-offset-posterior products` in as
many processes as there are lanes, on any machines. Set `POSTERIOR_DEVICE=cuda` and
`LOP_STREAMS=6` on a card, and `LOP_CLAIM`, `LOP_DONE` and `LOP_GATE` to share the units, as
the study's doc says. Then run `points` (the blocks), `assemble` (the approximation's
posterior), `lowrank` (minutes and about 10 GiB a survey) and `cg` (hours a unit, units shared
as the products'). The units ran with c0397d5 to 706e1bc, all of which give the same bits.

## 2026-12-29 — GO_3D_OBS: the third inversion, time shifts before L2

**Question.** The second run (2026-12-27) moved the shallow $v_p$ towards the truth and the
deep $v_p$ away from it, and one node under the seabed set its steps. Does a first stage on the
first arrivals' traveltimes, the remedy that worked on the long-offset Marmousi2 survey
(2026-12-13), move $v_p$ the right way below 1 km, and can L2 follow from there?

**Method.** `examples/go_3d_obs/elastic-shift.toml`: `elastic.toml`'s inversion (water held,
the update tapered within 1 km of each OBS, $v_p$ and $v_s$ free) in two stages, ten iterations
of `misfit = "traveltime"` with `max_shift = 0.9` s, then ten of L2 on the whole record. The
first stage sees only a window round each OBS's first arrivals. `examples/go_3d_obs/windows.py`
makes them: it picks the onset in the observed traces and in the start's (the first sample
whose envelope reaches $10^{-3}$ of the trace's largest), takes the later of the two plus 2 s,
and writes the upper hull of those times along offset as at most four lines a gather, mutes
with a taper of a period (1.25 s). On main at 1dc5d63 with c6d6cfa, as the second run; the
cards' tests passed on both machines first (13 on gauss, 6 on noether); then the start's shots
on gauss's card (31 min), the windows, and the inversion on both cards. The model was set
against the truth by depth after the first stage and at the end (`compare_depth.py`).

**Results.** *The windows*: 115 mutes for the 29 OBS, ending a median 2.4–3.1 s after the later
onset by gather. The start's first arrivals were early by a median 0.24 s (0.22–0.38 s in each
band of offset beyond 10 km, none within it), and 5.0% of the 24,824 traces were more than
`max_shift` off (15.9% at 10–20 km offset, none beyond 120 km), where the shift saturates and
gives no gradient. *Time and memory*: 28.8 hours (1,729 min), a gradient round 4,540–4,660 s as
in the second run, every step taken whole at its first trial. The inversion's plan came to 7.26
GiB against the second run's 5.13: a misfit with mutes holds a muted copy of the observed
traces (`Misfit::held_bytes`), 2.13 GiB here. *Misfit*: the time shifts fell to 78.6, 61.9,
58.0, 51.4, 48.4, 43.5, 40.4, 38.9, 37.2 and 35.7% of their start, `largest_change` 0.017–0.111
(over 0.1 only in the fourth and tenth). The L2 stage began at 96.1% of the L2 misfit the first
two runs started from, and fell to 99.5, 96.5, 94.0, 91.8, 90.4, 89.6, 89.1, 88.7, 88.3 and
87.9% of its own start: 84.4% of theirs, where the second run reached 82.4% and the first
73.5%. By depth below the seabed (ratios of the error to the start's, cosines of the update
with the true one):

| Below the seabed | $v_p$ start | run 2 | after the shifts | cosine | end | cosine |
|---|---|---|---|---|---|---|
| 0–250 m | 0.614 | 0.970 | 0.993 | +0.20 | 0.972 | +0.35 |
| 250–500 m | 0.438 | 0.961 | 0.961 | +0.62 | 0.931 | +0.73 |
| 500–1000 m | 0.344 | 0.974 | 0.876 | +0.72 | 0.855 | +0.76 |
| 1000–2000 m | 0.180 | 1.031 | 0.705 | +0.71 | 0.707 | +0.70 |
| 2000–4000 m | 0.083 | 1.045 | 1.412 | +0.08 | 1.468 | +0.09 |
| 4000–8000 m | 0.055 | 1.186 | 1.345 | −0.01 | 1.340 | −0.03 |
| 8–16 km | 0.045 | 1.128 | 1.824 | −0.06 | 1.763 | −0.06 |
| 16 km on | 0.024 | 1.234 | 1.847 | 0.00 | 1.730 | 0.00 |
| All rock | 0.106 | 1.006 | 1.067 | +0.13 | 1.046 | +0.15 |

| Below the seabed | $v_s$ start | run 2 | after the shifts | cosine | end | cosine |
|---|---|---|---|---|---|---|
| 0–250 m | 1.277 | 0.997 | 1.013 | −0.19 | 1.012 | −0.18 |
| 250–500 m | 0.977 | 0.996 | 1.027 | −0.21 | 1.028 | −0.19 |
| 500–1000 m | 0.727 | 0.989 | 1.073 | −0.40 | 1.069 | −0.33 |
| 1000–2000 m | 0.312 | 0.951 | 1.095 | −0.25 | 1.063 | −0.17 |
| 2000–4000 m | 0.127 | 1.017 | 1.041 | +0.13 | 1.042 | +0.08 |
| 4000–8000 m | 0.068 | 1.070 | 1.201 | −0.27 | 1.226 | −0.27 |
| 8–16 km | 0.059 | 0.987 | 1.042 | +0.04 | 1.031 | +0.06 |
| 16 km on | 0.028 | 1.079 | 1.186 | −0.06 | 1.175 | −0.07 |
| All rock | 0.209 | 0.993 | 1.044 | −0.13 | 1.040 | −0.12 |

*The time shifts move the shallow $v_p$ the right way, and further down than any run before*:
12% closer to the truth at 0.5–1 km and 30% closer at 1–2 km, cosines +0.72 and +0.71, where
the second run's $v_p$ went the wrong way from 1 km down. Its largest change, a patch 1.1 km
under the seabed at 123 km, 1.15 km from an OBS, went from 4095 to 2853 m/s, past the truth's
3180. *Below 2 km they move $v_p$ a long way with no relation to the truth* (cosines −0.06 to
+0.08), and its error grows by 35–85%. *They turn $v_s$ away in six bands of eight* (cosines
down to −0.40); its largest change, a patch 700 m under the seabed at 163.5 km, rose by 29%
where the truth is 0.6 of the start. With $v_p$ falling and $v_s$ rising, 29,825 nodes of the
rock were at $\lambda = 0$ after the first stage, a median 2.95 km under the seabed, where the
start had none (its smallest $v_p/v_s$ 1.669) and the second run's end 23. *L2 then gains a
little in the top kilometre and finds the second run's node again.* It moved 27.8% of the
rock's nodes by more than 1% in $v_p$ and 33.6% in $v_s$ but only 0.2% and 0.9% by more than
5%, and left the first stage's patches nearly where they were ($v_p$ at 123 km 2957 m/s, $v_s$
at 163.5 km 3071). From its second iteration `largest_change` was 0.116, 0.132, 0.124, 0.134,
0.155, 0.183, 0.199, 0.248 and 0.330, the cap taken by a node falling towards zero: the same
node as in the second run, 50 m under the seabed at 156.55 km, 2.45 km from an OBS, whose $v_p$
ended at 766 m/s (the truth 2084, the second run 743) and $v_s$ at 542 (the truth 665, the
second run 525). Its other large changes are on the same first row of rock, 1.2–2.5 km from an
OBS (154.2, 156.95, 168.55 and 168.85 km), all falling towards a soft truth and some past it,
and at 85.4 km, where the first stage had brought $v_p$ from 3761 to 2730 m/s (the truth 2410)
and L2 took it to 4556 (the second run 5054). At the end 5,878 nodes were at $\lambda = 0$ and
76,880 had $v_p/v_s$ under 1.5.

**Decision.** A first stage on the first arrivals' traveltimes is the first thing that has
moved $v_p$ the right way below 1 km under this seabed (to 2 km), but run as it was it is not a
start L2 can follow: it spoils $v_s$ and the deep $v_p$ on the way, and L2 after it fails as
the second run did, at the first row of rock under the seabed. Most likely, from what the data
hold: the first arrivals at the shots, in the water, are P waves, whose traveltimes $v_s$
barely changes, so $v_s$ takes only cross-talk from them; and the first row of rock, about
twice too fast in the start where the truth's sediments are soft, is where L2 puts its largest
steps, as it did in the second run. Why the deep $v_p$ moves so far is not traced. Not tested:
time shifts in $v_p$ alone, $v_s$ held; and an L2 stage after them that holds or smooths the
first rows under the seabed. Which comes next is the maintainer's choice.

**Reproduce.** On gauss's and noether's cards, from the repository's root, with the observed
traces of `examples/go_3d_obs/elastic-true.toml` in `out/go_3d_obs/elastic-observed` (`run
--shots`), as for the earlier runs:
`vibe-rations run --shots --gpu examples/go_3d_obs/elastic-shift.toml --out out/go_3d_obs/elastic-start`;
`python3 -I examples/go_3d_obs/windows.py out/go_3d_obs/elastic-observed out/go_3d_obs/elastic-start examples/go_3d_obs/elastic-shift.toml examples/go_3d_obs/elastic-shift-windowed.toml`;
`vibe-rations invert --gpu --worker "ssh noether vibe-rations worker --gpu" examples/go_3d_obs/elastic-shift-windowed.toml`;
then `examples/go_3d_obs/compare_depth.py` on `out/go_3d_obs/elastic-shift`, as before.

## 2027-01-02 — GO_3D_OBS: the fourth inversion, $v_p$'s time shifts, then L2 held under the seabed

**Question.** In the third run (2026-12-29) the first arrivals' time shifts moved $v_p$ the
right way down to 2 km under the seabed, but spoiled $v_s$ and the deep $v_p$, and L2 after them
again put every step's cap on one node of the first row of rock. With $v_s$ held during the time
shifts, and the first rows of rock under the seabed held during L2, does each stage keep what it
gains?

**Method.** Two inversions, each from the model the one before left. First,
`examples/go_3d_obs/elastic-shift-vp.toml`: the third run's first stage (ten iterations of
`misfit = "traveltime"`, `max_shift = 0.9` s, in the same 115 windows, which `windows.py` made
again from the third run's start shots), with `parameters = ["vp"]`. Then
`examples/go_3d_obs/elastic-l2-held.toml`: ten iterations of L2 on the whole record in $v_p$
and $v_s$, with the water held and the update tapered within 1 km of each OBS as before, and the
first 250 m of rock under the seabed held too: five rows of the 50 m grid. A new setting does
that: `[inversion] fixed_under_fluids = 250.0` holds every parameter at a solid node with a fluid
node of its column no further than 250 m above it. The build was the branch at bfb7feb, whose
src is main's with that setting added. The card tests passed on both machines first (13 on
gauss, 6 on noether). Both inversions ran on both cards, noether's as a worker, and
`compare_depth.py` set each result against the truth by depth.

**Results.** *Time and memory*: the time shifts took 1,003 min (their plan 7.04 GiB), and L2
took 850 min (5.13 GiB). Every step was whole at its first trial, but for the time shifts'
ninth: a step of 0.06 after four trials. *Unknowns*: 1,728,513 in the time shifts, $v_p$
alone. L2 had 3,422,416: the third run's 3,457,026 less the 17,305 nodes of the first 250 m of
rock, in $v_p$ and in $v_s$. None of those nodes changed. *Misfit*: the time shifts started
where the third run's had (916.8) and fell to 78.9, 62.1, 58.1, 49.8, 47.6, 44.9, 42.0, 41.0,
40.9 and 40.4% of their start (the third run: 35.7%), with `largest_change` 0.005–0.110. L2
started at 19.56, 94.0% of the 20.81 the first two runs started from (the third run's L2:
96.1%). It fell to 98.7, 93.3, 88.6, 84.4, 81.4, 78.5, 76.1, 74.1, 72.0 and 70.2% of its own
start: 66.0% of the shared start, the lowest of the four runs (the first 73.5%, whose water
moved; the second 82.4%; the third 84.4%). Its `largest_change` was 0.020 at the first
iteration, then 0.102–0.184. By depth below the seabed, the ratio of the error to the smoothed
start's error, and the cosine of the update with the true one ("L2 alone" is against the time
shifts' model):

| Below the seabed | $v_p$ start | run 3's end | after the shifts | cosine | end | cosine | L2 alone | cosine |
|---|---|---|---|---|---|---|---|---|
| 0–250 m | 0.614 | 0.972 | 0.994 | +0.20 | 0.994 | +0.20 | held | |
| 250–500 m | 0.438 | 0.931 | 0.962 | +0.65 | 0.850 | +0.70 | 0.883 | +0.59 |
| 500–1000 m | 0.344 | 0.855 | 0.882 | +0.74 | 0.834 | +0.70 | 0.946 | +0.33 |
| 1000–2000 m | 0.180 | 0.707 | 0.728 | +0.71 | 0.799 | +0.59 | 1.097 | −0.19 |
| 2000–4000 m | 0.083 | 1.468 | 1.301 | +0.10 | 1.530 | +0.11 | 1.176 | −0.29 |
| 4000–8000 m | 0.055 | 1.340 | 1.337 | −0.12 | 1.319 | 0.00 | 0.987 | +0.31 |
| 8–16 km | 0.045 | 1.763 | 1.461 | −0.02 | 1.285 | +0.15 | 0.880 | +0.46 |
| 16 km on | 0.024 | 1.730 | 1.629 | +0.01 | 1.694 | +0.07 | 1.040 | +0.40 |
| All rock | 0.106 | 1.046 | 1.023 | +0.14 | 1.007 | +0.20 | 0.984 | +0.21 |

| Below the seabed | $v_s$ start | run 3's end | end (L2 alone) | cosine |
|---|---|---|---|---|
| 0–250 m | 1.277 | 1.012 | held | |
| 250–500 m | 0.977 | 1.028 | 1.009 | +0.02 |
| 500–1000 m | 0.727 | 1.069 | 1.000 | +0.18 |
| 1000–2000 m | 0.312 | 1.063 | 0.983 | +0.23 |
| 2000–4000 m | 0.127 | 1.042 | 1.203 | −0.08 |
| 4000–8000 m | 0.068 | 1.226 | 1.364 | 0.00 |
| 8–16 km | 0.059 | 1.031 | 1.281 | −0.01 |
| 16 km on | 0.028 | 1.175 | 1.590 | −0.03 |
| All rock | 0.209 | 1.040 | 1.027 | +0.05 |

*With $v_s$ held, the time shifts gain as much in the top 2 km and spoil less below.* $v_p$
0.5–2 km under the seabed is within 0.02 of the third run's first stage (0.882 and 0.728 against
0.876 and 0.705). Below 2 km $v_p$ is still worse than the start, but less so (1.30–1.63
against 1.41–1.85), and over all the rock it ends at 1.023 against 1.067. Only 894 nodes were at
$\lambda = 0$ after them, against 29,825. Their largest change is the third run's patch again,
1 km under the seabed at 123 km: 4046 m/s went to 3125, just past the truth's 3169 (the third
run: 2853). The misfit ends 4.7 points higher than with $v_s$ free.
*With the first 250 m held, no node runs through the truth, but L2's largest steps move to the
next rows down at the same place.* Its largest change in $v_p$ is a patch 250–300 m under the
seabed at 156.6–156.75 km, just below the second and third runs' node at 156.55 km, 2.3–2.4 km
from an OBS. $v_p$ there went from 4296 to 2615 m/s, the truth 2475. In $v_s$ it is a patch
250–350 m down at 157.5–157.6 km, 1.5 km from that OBS: 2469 went to 901, past the truth's 1172.
Where the second and third runs' node fell to 0.36 of the truth, these stop near it, and
`largest_change` stayed at 0.184 or below (the third run's L2 rose to 0.330). Its other large changes in $v_p$ are falls 600–650 m under the seabed within 0.71
km of an OBS (153.1, 158.8 and 165.05 km; two end within 3% of the truth, one 16% below it), and a
rise at 85.4 km, 250 m down, from 3524 to 4459 m/s, where the truth is 2907. The second and third
runs' L2 raised $v_p$ there too. In $v_s$, 84.5 km rose 54% where the truth is 12% above the start.
*Against the time shifts' model, L2 moved $v_p$ the right way at 250–1000 m and below 4 km*
(cosines +0.31 to +0.46 there), taking back part of the time shifts' damage at depth. But it gave
back part of their gain at 1–4 km (1.097 and 1.176, cosines −0.19 and −0.29). It moved $v_s$ a little the right way at 0.5–2 km
and the wrong way below 2 km. 13,363 nodes' $v_s$ changed by more than 20%, and 16,678 nodes of
the rock ended at $\lambda = 0$ (the third run's end: 5,878). *Over all the rock neither
parameter beats the smoothed start*: $v_p$ ends at 1.007 and $v_s$ at 1.027. $v_p$ at 250–1000 m
(0.850 and 0.834) is the best of any run, and at 1–2 km (0.799) second to the third run (0.707).

**Decision.** Both holds did what they were for. Holding $v_s$ during the time shifts keeps
their gain in $v_p$ and removes most of their damage, as the third run's entry expected. Holding
the first rows under the seabed stops a single node collapsing. L2 then reaches a lower misfit
than any run so far, but still doesn't leave a better model overall. Why it still worsens $v_s$
and the $v_p$ at 1–4 km is not traced: its largest steps stay in patches 250–650 m under the
seabed within 2.5 km of an OBS. The rise at 85 km, in the second and third runs too, is not
traced either. Not tested: L2 in $v_p$ alone
after the time shifts, $v_s$ held throughout; a longer traveltime stage before L2; lower
frequencies first. Which comes next is the maintainer's choice.

**Reproduce.** On gauss's and noether's cards, from the repository's root, with the observed
traces in `out/go_3d_obs/elastic-observed` and the third run's start shots in
`out/go_3d_obs/elastic-start` (both `run --shots`, as before):
`python3 -I examples/go_3d_obs/windows.py out/go_3d_obs/elastic-observed out/go_3d_obs/elastic-start examples/go_3d_obs/elastic-shift-vp.toml examples/go_3d_obs/elastic-shift-vp-windowed.toml`;
`vibe-rations invert --gpu --worker "ssh noether vibe-rations worker --gpu" examples/go_3d_obs/elastic-shift-vp-windowed.toml`;
`vibe-rations invert --gpu --worker "ssh noether vibe-rations worker --gpu" examples/go_3d_obs/elastic-l2-held.toml`;
then `examples/go_3d_obs/compare_depth.py` on `out/go_3d_obs/elastic-shift-vp` and
`out/go_3d_obs/elastic-l2-held`, as before.

## Open questions

- **A test that discriminates the misfits.** The slow start (2026-11-21) left the deep model
  untouched with every misfit in 8 iterations; a survey with more wavelengths to the targets,
  more iterations and the near-surface held (or the receivers' side of the illumination) is
  needed to show whether time shifts, phases or frequency continuation widen the basin here
  [@bunks1995; @luo1991; @fichtner2008]. Windows for single arrivals are now mutes
  (2026-11-21, "Mutes and windows"); choosing them per trace from the observed data is not.
- **Smoother time shifts.** The parabola's shift is continuous but its derivative jumps
  where the correlation's peak changes lag, which limits the finite-difference check to
  $10^{-4}$; Newton's method on the correlation's band-limited interpolant would be smooth and
  unbiased at the cost of every lag of every trace.
- **The phase misfit's scale** is the stage's corner frequency; a low-passed spectrum peaks
  at about 0.85 of it (a research agent's measurement), so $\sigma = 1/f_c$ may be 15% short.
  The receivers' side ignores a stage's filter too.
- **Inverting Marmousi2's elastic data.** From a start smoothed over 250 m, the slow waves
  along the seafloor carry most of the misfit (four fifths within 1 km of the source, more
  than half after a 400 m/s line) and the part of its gradient that turns $v_s$ away from the
  truth below 750 m (2026-11-21, "Where Marmousi2's misfit lies"). Frequency stages, time
  shifts, the phase misfit and the receivers' side don't get round them in five iterations
  (2026-11-21, the four Marmousi2 entries after it): the stages keep $v_s$ right down to 1 km, the phase misfit $v_p$, and
  nothing recovers either below 1 km. Muting them (2026-11-21, "Marmousi2: L2 with the slow
  seafloor waves muted" and the two entries after it) stops the damage: L2 then improves $v_p$
  down to 1 km and leaves $v_s$ alone, but the low-frequency slow waves that had helped $v_s$
  go too; kept at 0.6 Hz and muted above, they help $v_s$ above 1 km and hurt it below
  (2026-11-21, "Marmousi2: the slow waves kept at 0.6 Hz, muted above"). What the mute leaves
  of $v_s$'s gradient at 1–1.5 km points slightly away on both components, from arrivals before
  the line, not split further ("Marmousi2: what the mute removes"). On the held-out western
  part the ranking reverses (2026-11-23, "Marmousi2: the held-out western part"). Its start
  predicts the slow waves within half a cycle, so L2 alone recovers $v_s$ best and the mute
  makes $v_p$ worse near the seafloor. Whether to mute depends on cycle skipping, which
  nothing yet tests from the data. The whole section shows both within one survey: with the
  central part's mute, $v_s$ improves where the start is within half a cycle and drifts
  away at 10.5–14.5 km, where it isn't (2026-11-23, "Marmousi2: the whole section, muted
  L2"). Written but not run (`studies/marmousi2_study.rs`): muted
  L2 with the receivers' side
  (`muted_l2_with_receivers_side`), time shifts in a window around the early arrivals, then L2
  (`windowed_time_shifts_then_l2`) and muted L2 for twenty iterations (`muted_l2_longer`);
  L2 with the wavefields rebuilt (`l2_rebuilt`) has since matched L2 with checkpoints
  (2026-11-24). A test from the data of whether the slow
  waves are within half a cycle (2026-11-25, "Marmousi2: the slow-wave phase check") tells
  the parts apart, and the mutes it decides keep the west's L2 result, but in the centre
  recover only a third to a half of the plain mute's gain for $v_s$ below 750 m: what turns $v_s$ away
  there is not only cycle skipping. Split by the check's mutes (2026-11-26, "Marmousi2: a
  start smoothed through its slownesses, the check's split, and a hard seabed"), it is the
  slow waves beyond 300 m on the sides the check passes whole; a start smoothed through its
  slownesses (+11.4% under the central seafloor against +18.2%) moves the wrong-way update
  up rather than removing it; with Poisson's ratio capped at 0.25, as in the literature,
  $v_s$ moves the right way at every depth. Layer stripping by depth (`fixed_below`; 2026-11-26,
  "Marmousi2: layer stripping by depth") ends where L2 alone does in the centre, whose top
  250 m inverted alone barely moves, and costs the west $v_p$. With the truth put back under
  the seafloor in the start (2026-11-28, "Marmousi2: the true model under the seafloor in the
  start") the centre's $v_s$ update below 750 m no longer points away but still adds error,
  and the top, left free, is spoilt; the same start with the top held fixed is not run. Not
  written: the phase misfit with
  the mute; a
  first stage below 0.6 Hz (a 0.45 Hz low-pass keeps 0.8% of a 1.2 Hz Ricker's energy, a 0.6 Hz
  one 2.9%, enough for noise-free data); the slow waves' speed picked from the observed gathers,
  which stacks and f-k spectra within 1 km couldn't do.
- **Free surface for long stencils.** Replace stress imaging with a formulation of matching
  order [@mittet2002; @kristek2002], e.g. staggered summation-by-parts closures
  [@oreilly2017], which keep the exact discrete adjoint. Measured on Lamb's problem
  (2026-11-22, "The free surface against Lamb's problem"): the Rayleigh wave misfits by
  15–28% at the default's sampling, about 1% fast (second order) and 3–6% too large. The
  excess is the evenly mirrored $v_z$'s kink, read by sources and receivers on the surface
  (2026-11-23): about 11% per unit $kh_R$ per end, none with both at $h/2$. Continuing the
  mirrored fields with a one-sided slope (`surface_slope`, opt-in, 2026-11-23) leaves about
  2.5%; the boundary condition's slope, model-dependent, would be exact at every wavenumber.
  Whether either should be the default is open. The horizontal component (Pekeris's eq. 66, elliptic integrals)
  is not measured.
- **Interfaces.** At normal incidence, measured (2026-11-21, "A planar interface"):
  node-sampled layers put an interface midway between nodes (first-order error),
  band-limiting density and compliances [@mittet2017] makes it second order wherever it
  lies, and the stencil's order doesn't matter. Band-limited layers are the default
  (2026-11-21, "Band-limited layers, opt in"; 2026-11-22, "Band-limited layers by default").
  Dipping interfaces and a disk were measured in 2D against finer grids (2026-12-05,
  "Dipping interfaces and MLAA"): the band-limited step along the normal is the best
  sampling at every dip, and spheres, still sampled at the nodes, should take it. Still
  open: how accurate the water rule is against a fluid–solid reference (Scholte waves);
  oblique incidence against an exact reference, which needs plane waves at an angle in a
  grid whose sides wrap around; dipping interfaces in 3D; and the S reflection's
  second-order error at the point densities FWI runs at.
- **Source and receiver positions.** Between nodes they now interpolate with the stencil's
  own weights (2026-11-22, "Sources and receivers between nodes"). Still open: sources and
  receivers at a fluid–solid interface or near a sharp contrast, where interpolating across
  it smooths what they see [@petersson2016].
- **Optimised coefficients, further.** Weight the error by the wavelets' spectrum and the
  model's range of speeds instead of $(\xi/\beta)^{-2}$; measure the observed order under grid
  refinement (the band shrinks with $h$, so the operator tends to Taylor's); and choose the
  band an inversion pins (the starting model's slowest wave, or the lowest speed allowed).
  Gradients with them agree with finite differences (2026-11-20, the adjoint and gradients
  with the new defaults).
- **Order 12 or 16 by default?** Not for the gradient's sake: from 4.6 points per shortest S
  wavelength every order from 8 up leaves the wavefields' part of the gradient's error at
  0.01–0.05%, and order 8 has 0.26% at 3.5 (2026-11-21, "The gradient against the exact
  kernels"). The case for them is cost on coarse grids (2026-11-20, optimised coefficients).
  (That entry also settled the time error in gradients: the transform takes it out.)
- **Absorbing layers at high order.** Tune the profile or width so reflection returns to
  $-76$ dB.
- **Splitting the updates by grid and machine.** The bands of four rows in whole columns made
  the central Marmousi2 part, whose planes stay in cache, 16% slower on the Mac and its
  gradient 20% (2026-11-26, "The faster updates on the Mac"): 8% on one thread, the rest from
  11 tasks on 10 unequal cores. Whole planes, or shorter columns, when a grid has few bands
  for the threads might recover it, but shorter columns lost 8–10% there on gauss; measure on
  both machines before making a rule.
- **Error propagation into adjoint fields and gradients.** Forward-field error (dispersion,
  interfaces, free surface, layers), reconstruction error (time-reversed propagation in single
  precision; the non-reversible layers [@dussaud2008; @aaker2020]), and their effect on
  gradients and inversions [@tromp2005; @fichtner2006; @fichtner2011]. Settled: adjoint
  consistency (the dot-product entry) and the gradient of the discrete run against finite
  differences (the gradient entry), with an exactly replayed forward field, and the error of
  rebuilding it backwards from the band (2026-11-20: single-precision round-off,
  $10^{-7}$–$10^{-6}$ of the gradient, set by the field's loudest stretch in a segment; the
  layers and the free surface add nothing), against rebuilding it inside a one-node surface
  as Aaker et al. do [@aaker2020gji] (2026-11-27: $10^{-5}$–$10^{-3}$ of the gradient, the
  injection's shape, not round-off). Still open there: why a water layer drifts five
  times more (and with band-limited layers twice that again, 2026-11-22), and whether that
  drift moves an inversion; why the surface's gradient error was 10–100 times smaller on
  `examples/layered.toml` than on the small study model, and whether recording a second
  plane (a dipole term) would close most of its gap to the band for far fewer values. Dispersion in a homogeneous full space
  is settled too, against the exact kernels (2026-11-21, "The gradient against the exact
  kernels"): at the defaults the wavefields put 0.26% into the gradient at 3.5 points per
  shortest S wavelength and $\le 0.05\%$ from 4.6, less than into the traces; with the time
  error kept, or order 4, more. Still to measure: interfaces and the free surface, which have
  no closed-form kernels, against finer grids [@mittet2017]; and whether an inversion's model
  error follows the gradient's (data from a fine grid inverted on coarse ones).
- **What the Hessian adds, beyond one source and one column.** The poster's survey
  (2026-11-27, "The SEG 2018 poster's Hessian matrix") says Gauss–Newton is the Hessian when
  the layers absorb and the fit is good, and that the second-order part's diagonal is the
  gradient times a constant. Open: the trade-off between $v_p$ and $\rho$ with more sources
  and offsets (a question about $G$, cheap by blocks); the same matrix along columns of a
  realistic section in 2D; the EGU talk's own geometry (4 × 3 km, the inclusion 1900 m deep)
  on a fine grid, which would say how much of its 32 Hz checkerboard is physical; the
  self-term's form for $v_s$ and $\rho$, whose stress glut is not isotropic; and whether
  point-spread functions of $G$ at nodes a few wavelengths apart (one Born run for many
  nodes) make a preconditioner that beats the illumination, which the diagonal alone did
  not (2026-11-27, "The Hessian").
- **Newton at Métivier et al.'s contrast.** Two disks half again and twice as fast as the
  background scatter enough to make the full Hessian indefinite and Gauss–Newton's curvature
  five times too large, and still L-BFGS led at equal work (2026-12-23, "Newton where the
  waves scatter many times"). Open: a pair five to thirteen times as fast, from a homogeneous
  start, where Métivier et al. [@metivier2013] saw L-BFGS's line search fail and full Newton
  converge; and whether a truncated Newton that follows the negative curvature, rather than
  stopping at it, would use what the full Hessian knows there.
- **LOH.1's limit, and the plain damping's default.** Settled by a second reference
  (2026-12-08): the organisers' file is about 2 ms late and 1.2–1.9% small with a signal
  before the arrival, SW4 converges to Axitra's traces, and the solver does once a
  first-order term (most likely the free surface's) is allowed for. Still open: why the file is late and
  small (its spike's definition, or its processing), and whether the solver's first-order
  part is all the surface's reading or also the mirror's effect on surface waves. And
  the plain damping that
  keeps soft sediments stable changes the traces by 8% there, by reflecting the trapped
  surface waves: should
  `pml_sponge` follow the near-surface's $v_p/v_s$ instead of being on whenever there is a
  free surface, and how small can it be where it is needed?
- **The Hessian for $Q$.** The quality factors are unknowns of the inversion, with a
  gradient that is exact against differences and against Born's sensitivity (2026-12-18).
  The Born run and the Hessian's products take a change of $1/Q$ too (2026-12-21), exact
  against differences and against the full space's $J^T J$, so probes and Newton's steps
  take the quality factors. Open: rows and columns for $Q$ in the Hessian's block between
  nodes; and how $Q$ trades off
  against the speeds, which visco-acoustic inversions found to need a strategy of its own
  [@kamei2013]. In the full space the data tell $1/Q_s$ from $v_s$ by their phase (cosine
  0.15) and barely see $1/Q_p$. Not tried: the speeds and the quality factors free
  together, noise, a survey that sees P, a layered model. With $Q$ held a gradient costs
  1.45 times an elastic one's time on gauss's CPU and 1.7–1.9 times on its card
  (2026-12-14, 2026-12-18); a product of the Hessian hasn't been timed.
