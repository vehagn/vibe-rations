---
name: run-simulation
description: Set up and run a vibe-rations simulation - write the TOML configuration, size the grid and time step, run it, and read the traces, gathers and snapshots it writes. Use when asked to model a scenario, make an example, or produce seismograms or wavefield pictures.
---

# Running a simulation

## 1. Start from an example

Copy the closest of `examples/explosion.toml` (homogeneous half-space, explosion),
`examples/layered.toml` (layers, double-couple earthquake), `examples/sphere-inversion.toml`
(two force shots and an `[inversion]` section, small enough to invert in a browser) or a 2D
one, `examples/explosion-2d.toml` or `examples/layered-2d.toml` (`points = [nx, 1, nz]`,
seconds to run) into `out/` for experiments, or
into `examples/` for a new example (`tests/examples.rs` then requires it to set up without
warnings and to say what to watch for in a `# Look for:` paragraph of its first comment
block, which the web page shows). Every key is documented in `src/config.rs`; unknown keys
are errors.

**In 2D** a trace's tail never ends, so the time-dispersion transform (the default) needs a
record well past the last arrival that matters; the 2D examples set
`remove_time_dispersion = false` instead, which steps at 0.3 of the limit (2.8 times the
steps, cheap in 2D) and keeps the snapshots free of time error too.

For a realistic model, `[model.files]` takes `.npy` arrays, (nz, ny, nx) or a section
(nz, nx) repeated along y; `vibe-rations extrude` makes them from 2D SEG-Y sections.
`examples/marmousi2-50m.toml`, `examples/marmousi2-central.toml` and `examples/marmousi2/`
use Marmousi2 (after `just marmousi2`).

**Attenuation.** Give a layer, a sphere or the model files `qp` and `qs` and the run is
visco-elastic (`examples/loh3.toml`): `[attenuation]` sets the `mechanisms` (three by
default, which hold $Q$ within 5% over two decades), the `band` and the
`reference_frequency` the model's speeds are those of (by default the sources' dominant
one). `plan` prints how well $Q$ is held (`loss`) and counts the memory, about twice an
elastic run's, as is the time. $Q$ below 5 is refused, and so is a `qp` too high for its
`qs` (the bulk modulus would gain energy: $Q_p \le \tfrac34 (v_p/v_s)^2 Q_s$). `gradient`
and `invert` take such a model too, with $Q$ held, on the CPU or with `--gpu`; they replay
checkpoints, and `--reconstruct`, `--surface` and `reconstruct = true` are refused.

Positions are metres from the first node; z points down; with `free_surface = true`
(default) z = 0 is the surface.

## 2. Size the grid

Check these before running; `just in plan <config>` prints all of them without setting the
run up, however large (`--json` for a program), and `just in check <config>` sets it up:

- **Points per wavelength.** At the default (eighth order, optimised coefficients, time
  error removed), 3.5–4 for about 1% misfit after ten wavelengths (it warns below 3.5):
  $h \le v_{\text{slow}} / (4 \cdot 2.5 f_0)$, with $v_{\text{slow}}$ the slowest S speed (P in
  fluids) and $f_0$ the wavelet frequency. Orders 12–16 get there at 3 (it warns below 3);
  with Taylor coefficients order 8 needs 4.5, and fourth order 8–9 (README, "Accuracy").
  The coefficients are designed for the run's own points per wavelength, which depends on
  the slowest wave; an inversion should pin it with `[scheme] optimised_for`.
- **Absorbing layers** of `pml_width` nodes (default 20, at least 10) line the sides and
  bottom. They are inside the grid, so add 2 × `pml_width` nodes to the region of interest
  and keep sources and receivers out of them (it warns).
- **Time step:** automatic at a fraction $C = 0.85$ of the limit,
  $\Delta t \le 1 / \big(v_{p,\max} \sum_n |c_n| \sqrt{\Delta x^{-2} + \Delta y^{-2} + \Delta z^{-2}}\big)$.
  The fastest $v_p$ sets it. That large a step is only accurate because leapfrog's time error
  is taken out of the traces by default (`[scheme] remove_time_dispersion`; Wang & Xu 2015,
  Koene et al. 2018): traces are final only after the last step, and snapshots stay warped.
  With `remove_time_dispersion = false` the step drops to 0.3 at orders above 4; don't raise
  it there, accuracy collapses. Orders 12–16 with the transform and optimised coefficients
  are the most accurate per unit of compute: order 12 at 3.0 points per wavelength beats
  order 8 with Taylor coefficients at 4.6, for a quarter of the compute (README, "Accuracy").
- **Cost:** `just in plan <config>` gives the memory of every way to run it (run, shots,
  gradient by strategy, invert, and on the GPU a forward run's, a gradient's and an
  inversion's, a shot's gradient at a time) and the disk its outputs take, and
  `just in memory <config>` one of them part by part, without building
  anything (add `--gradient` for a gradient run, which needs many times more: checkpoints
  and a replayed segment, about $42\sqrt N$ bytes per padded node for $N$ steps; `--invert`
  for an inversion, which adds L-BFGS's memory), and `run`/`check`/`gradient`/`invert`
  refuse runs larger than the memory available (the container
  has about 23 GiB). Roughly $4 \cdot 17 \cdot (n_x + 2L)(n_y + 2L)(n_z + 2L)$ bytes plus the
  model, the layers and the traces, with $L$ the stencil half-length (4 at order 8). Time
  $\approx$ nodes $\times$ steps $/\, 1.7 \times 10^8$ seconds in the container at order 8.

## 3. Sources and wavelets

One of `explosion`, `moment = { xx, yy, zz, xy, xz, yz }`, `double_couple = { strike, dip,
rake, m0 }` (x north, y east, z down) or `force = [fx, fy, fz]`. The wavelet is the moment
rate (or force): a Ricker peaks at 1, so its amplitude is a peak rate; a Gaussian has unit
area, so its amplitude is the final moment. A Gaussian leaves a static stress around the
source; avoid `p` snapshots near it.

## 4. Run

```bash
just in run out/my-run.toml     # progress every 2 s; --quiet to silence it
```

It stops with an error if the wavefield blows up; see the `debug-instability` skill.

## 5. Read the results

In `[output] dir`:

| File | Content |
|---|---|
| `vx.npy` … `p.npy` | float32, shape (receivers, samples) |
| `time.npy` | sample times; the first is dt/2 (velocities lag stresses by half a step) |
| `receivers.csv` | receiver positions, in metres |
| `run.json` | dt, steps, accuracy figures, warnings; how fast it went: `setup_seconds`, `wall_seconds` (stepping only), `cell_updates` (nodes × steps), `mcells_per_second` (their ratio, in millions: a machine profile's speed at `order`), `threads`, `kernels` |
| `gradient.json`, `inversion.json` | the same speed fields, the work counted in forward runs (`forward_runs`; see below) |
| `*_gather.png` | a column per receiver, time down, each trace scaled to its own peak |
| `snapshots/<field>_<plane><index>_<step>.png` | blue negative, red positive, colour $\propto \sqrt{|u|}$; grey shows the model, darker in the layers |

**Recorded speeds** are in the terms of the Plan tab's machine profiles (`Profile`,
`estimate_time` in `web/src/settings/estimate.rs`): a forward run's Mcell/s at `order`,
`mcells_per_second` = `forward_runs` × `cell_updates` / `wall_seconds` / 10⁶, where
`cell_updates` is one forward run's nodes × steps. `wall_seconds` leaves out set-up
(`setup_seconds`, beside it) and writing outputs: a run's is its stepping, as the progress
line times it (the server's: its chunks, not its pauses); a gradient's the whole gradient
(a GPU's opening included). `forward_runs` is 1 for a run; a gradient counts as the middle
of the planner's range (`speed::gradient_runs`: 4.75 on a CPU, 5.55 on a GPU, ×1.16 rebuilt,
×1.25 inside a surface); an inversion counts its runs as they happen (forward runs for
line-search trials and receivers' runs, gradients for each shot at each stage's start and
step, and for probes; a search's first trial made as the gradient run is that gradient and
no forward run), its time its runs' own, their set-ups included. A profile at the
speed recorded puts `estimate_time`'s range for the same run evenly around the time taken:
for a run or a gradient the planner adds set-up besides, and for an inversion timed by
inversions' speeds it adds none (`Profile::set_up_in_speed`), as it is in the speed. Adding
it timed a sphere inversion that took 14.9 s at 18.7–20.1 s (the research log, "An
inversion's speed and its runs' set-up").
A run server lists the speeds of the runs it finished (`GET /api/info`'s `speeds`,
`vibe-rations remote HOST info`; `machine::Ran`), a few of each kind on each device. The
page's Plan tab takes one from the file itself (**Import run.json…**,
`settings::imported_speed`, which reads it with the same `Ran::parse`) as a machine of its
own to time runs on; a file from before speeds were recorded is refused, saying so.

Look at the PNGs with your image-reading tool, a mid-run snapshot and the last one at
least. Check that waves leave through the darker layers without coming back, and that the
arrival times in the gather fit distance / speed.

```python
import numpy as np
vz, t = np.load("out/explosion/vz.npy"), np.load("out/explosion/time.npy")
```
