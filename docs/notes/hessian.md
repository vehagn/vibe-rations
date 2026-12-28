# Notes on the Hessian: products, the matrix between nodes, the posterior's error bars

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **What long offsets add to the posterior, and its bars at points exactly**
  (`studies/long_offset_posterior.rs`, `just long-offset-posterior <name>`; the log's "What
  long offsets add to the Hessian", 2026-12-28). Marmousi2's long-offset survey cut to 2D, at
  the true model, every offset against those within 4.5 km, one absolute noise for both. What
  the code doesn't show: (1) **a low-rank posterior short of the data's directions compares
  ranks, not surveys.** At 752 directions both surveys were rank-limited at every noise
  level ($\sigma^2 c$ times the smallest kept eigenvalue 112 and 68 at 30%, 10.1 and 6.1 at
  100%). The exact bars at nine points are 2.0–3.3 times narrower at 100% and 4.3–10.2 times
  at 30%, ρ's the most, and the survey with more curvature past the rank is overstated more:
  every offset's bars over the near ones' came out 0.82–1.09 by the approximation and
  0.71–0.91 exactly, and the deep vs–ρ correlation near 0 where it is −0.20 to −0.38. Where
  $\sigma^2 c \lambda_k$ at the last kept direction isn't small against 1, the bars and the
  correlations are the rank's. (2) **Deflated CG gives a point's bars exactly for a few
  hundred products** (`cg`, after `lowrank`): $(I + \sigma^2 c A)x = L^T e$ preconditioned by
  $(I + \sigma^2 c \hat A)^{-1}$, the variance bounded below by Gauss's quadrature and above by
  Gauss–Radau's from the steps' own coefficients, with $\mu = 1 - 2\sigma^2 c \nu$ from the
  approximation's shift $\nu$ (too large a $\mu$ and the Radau sum is no bound: the dense test,
  `conjugate_gradients_bound_the_posterior_from_both_sides`, fails). Stopped at a gap of 1% of
  the lower bound (0.5% in the bar), a point's six solves (three parameters, two surveys) took
  68–69 products together at 100% and 219–230 at 30%; the survey with every offset needs the
  more steps (12–13 against 10, 38–44 against 30–34), its curvature reaching further past the
  approximation. The correlations come from the solves' cross terms, within
  $\sqrt{\text{gap}_a\,\text{gap}_c}$. (3) **On a card a study's host work runs on its
  streams** (`posterior::on_products`: a pool of `POSTERIOR_STREAMS` threads, this study's
  `LOP_STREAMS`), not on the process's pool: `--threads` and `RAYON_NUM_THREADS` don't reach
  it, and with two streams gauss's card sat idle while two host threads transformed traces
  (the note "A card waits on its host where a survey has many receivers"). Six streams kept
  both GTX 1080s busy. (4) A unit is claimed by `mkdir` (through ssh from the other machine),
  gated before each step, and a CG unit saves its solves after every step, so a unit the CPU
  gave up was taken over by a card between steps and ended with the bits it would have had.
  (5) **What long offsets add** there: bars about a fifth narrower for vp, vs and ρ at every
  depth tried (vp at 2.5 km 10–18%), as 1.6–1.9 times the curvature gives, and no correlation
  moved by more than 0.053.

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
