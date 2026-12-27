# Notes on a medium that attenuates: the forward run, gradients and the Hessian with Q, Q as an unknown

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **The medium is decided once** (`crate::medium`, `Solver::medium`, `Solver::medium_with`,
  `Adjoint::in_medium`, 2026-12-27, the code quality check's finding 6). The code for $Q$
  first hung off `Option`s: eleven fields across the adjoint, gradient, Born and Hessian
  runs and their GPU twins, each tested on its own, with 46 `expect`s that said what one
  part assumed of another (that a run kept its relaxations when the solver relaxed, that
  sums for $1/Q$ came with a medium that has it). Nothing stopped one part from taking the
  elastic branch while another took the lossy one. Now a run's parts are a
  `Medium<Elastic, Lossy>`, made where the run is set up from what the solver is;
  `medium_with` pairs parts made for one medium with the solver and panics on a mismatch,
  and a lossy arm gets the solver's `Relaxation` and `Loss` as an `Attenuating` view
  rather than unwrapping them. The elastic arms keep their operations, so every bit is what
  it was (physics lines, the command line's files, the `…_bit_for_bit` tests). A trait
  method called in the wrong medium is `unreachable!` where it used to read empty arrays.
  Still `Option`s, each made once where its run is set up and read in one place: the
  adjoint's own `relaxed` (private; only `Keeping` reaches it), `MaterialChange`'s change
  of $1/Q$, and on the GPU `Keeper`'s `lossy` and the correlations' `relaxing`.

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
  (the note "Attenuation" below, point 5): a checkpoint holds six arrays more a mechanism, so the default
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
