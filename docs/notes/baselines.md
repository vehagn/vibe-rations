# Notes on the physics tests' baselines at the default scheme

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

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
