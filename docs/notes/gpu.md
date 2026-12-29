# Notes on the step, gradients and the Hessian on a GPU, through CUDA and OpenCL

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **A card waits on its host where a survey has many receivers** (c6d6cfa `Terms::by_target`,
  f725935 in `src/tdt.rs`; the log's "What long offsets add to the Hessian", 2026-12-28). The
  long-offset Marmousi2 survey in 2D has 641 two-component receivers a node apart and a step
  of 123,000 nodes. (1) **`inject` added every term in one thread**, since terms may share a
  value: an adjoint run's residuals are 10,256 terms a step at order 8, each a chain of
  dependent reads, about 0.8 µs a term on a GTX 1080, so a Gauss–Newton product took more
  than 9 minutes on gauss's card against 290 s on eight of its CPU threads. Now each
  injected range's terms come grouped by target, the field and index they add to, each
  target's in the order it came (a stable sort), and a thread takes a target: its first
  term's thread adds all of them in turn. So no two threads add to one value and each value
  gets the bits it had. The pressure residuals' terms (`pressure_terms`) go the same way;
  receivers' terms (gathered, read in order) and `impulse` (a medium that attenuates, one
  thread) stay as they were. With each target's terms reversed, the gradient's card test
  fails. (2) **Then the traces' time-dispersion transform held the card up**: four
  transforms of 1,282 traces a shot a product, on the host. Four frequencies turned side by
  side in one pass over the samples take 1.7–1.9 ms for a 7,000-sample trace with 169
  frequencies, against 5.3 ms one at a time (eight spill registers: 2.2 ms), each output
  value's frequencies still added in the order they were, so the bits are the same (a test
  holds the pass against the one-at-a-time sums). (3) With both, and six streams (the note
  "What long offsets add to the posterior, and its bars at points exactly"), a product took
  66 s on noether's card and 74–79 s on gauss's, which shares its CPU with other work.
  **Look at the host's share before tuning a kernel**: a step of a tenth of a millisecond on
  the card was hidden behind milliseconds a trace on two host threads.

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
