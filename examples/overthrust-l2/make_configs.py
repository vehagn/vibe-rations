"""Writes this directory's four configurations, the L2 baselines of Alfarhan et al. (2026) on
the SEG/EAGE Overthrust model (section 3.3), whose many sources and receivers are tedious by
hand: `python3 make_configs.py`. What the paper leaves open is chosen here and said so."""
import os

here = os.path.dirname(os.path.abspath(__file__))
PML = 16
F0 = 5.0

HEADER = {
    "2d": """# The 2D Overthrust case of Alfarhan et al. (2026), section 3.3.1, as their plain L2
# baseline: acoustic (vs = 0, rho = 1000), the model's 456th slice along y, 12.5 km of it,
# 187 x 25 m down under 500 m of water; 30 explosions 430 m apart and 501 pressure receivers
# every 25 m at the water's surface, a 5 Hz Ricker, 4 s. Absorbing on every side (no free
# surface), as Devito's examples. make_model.py makes the files, make_configs.py this file.
""",
    "3d": """# The 3D Overthrust case of Alfarhan et al. (2026), section 3.3.2, as their plain L2
# baseline: acoustic (vs = 0, rho = 1000), the model's first 10 x 7 km by 4.5 km down taken
# every other sample (200 x 140 x 90 at 50 m) under 500 m of water; 70 explosions on a 1 km
# grid and 28,000 pressure receivers every 50 m at the water's surface, a 5 Hz Ricker, 5 s.
# Absorbing on every side. At 50 m the water's shortest wavelength (1500 m/s at 12.5 Hz) has
# 2.4 points, under the 3.5 the plan asks for: the paper's grid, and observed and synthetic
# traces come from the same grid. make_model.py makes the files, make_configs.py this file.
""",
}

INVERSION = {
    "2d": """
[inversion]
observed = "../../out/overthrust-l2/observed-2d"  # relative to this file
parameters = ["vp"]
fixed_above = 900.0  # the layer and the water, which the paper holds fixed

[[inversion.stage]]  # stage 1: the early arrivals; 100 iterations, as the paper's Figure 10
iterations = 100

[[inversion.stage.mute]]  # the paper masks what follows the direct arrival; our line:
keep = "before"           # the water's direct wave, the Ricker's delay (1.2 / 5 Hz) and
velocity = 1500.0         # a period, tapered over a period
delay = 0.44
taper = 0.2

[[inversion.stage]]  # stage 2: all the data, 100 iterations, as Figure 10
iterations = 100
""",
    "3d": """
[inversion]
observed = "../../out/overthrust-l2/observed-3d"  # relative to this file
parameters = ["vp"]
fixed_above = 1300.0  # the layer and the water, which the paper holds fixed

[[inversion.stage]]  # stage 1 alone: the paper's L2 stopped after 17 iterations, with no
iterations = 17      # stage 2

[[inversion.stage.mute]]  # the paper masks what follows the direct arrival; our line:
keep = "before"           # the water's direct wave, the Ricker's delay (1.2 / 5 Hz) and
velocity = 1500.0         # a period, tapered over a period
delay = 0.44
taper = 0.2
""",
}


def grid(dim):
    h, n, duration, dt, ppw, files = {
        "2d": (25.0, (501, 1, 207), 4.0, 0.0019, 4.8, "25m"),
        "3d": (50.0, (200, 140, 100), 5.0, 0.003, 2.4, "50m"),
    }[dim]
    nx, ny, nz = n
    points = [nx + 2 * PML, 1 if ny == 1 else ny + 2 * PML, nz + 2 * PML]
    return h, f"""[grid]
points = {points}  # {nx} x {ny} x {nz} at {h:g} m inside {PML}-node layers on every side
spacing = {h}

[time]
duration = {duration}
dt = {dt}  # held for truth and start alike: about 0.85 of the limit at 6000 m/s

[boundary]
free_surface = false  # absorbing on every side, as Devito's examples
pml_width = {PML}
pml_vp_max = 6000.0

[scheme]
order = 8
optimised_for = {ppw}  # 1500 m/s at 2.5 x 5 Hz on {h:g} m
""", files


def survey(dim, h):
    top = PML * h
    if dim == "2d":
        xs, ys = [top + 430.0 * i for i in range(30)], [0.0]
        receivers = f"""[receivers]
components = ["p"]

[[receivers.line]]  # 501 at the water's surface, every 25 m
from = [{top:.1f}, 0.0, {top:.1f}]
to = [{top + 12500.0:.1f}, 0.0, {top:.1f}]
count = 501
"""
    else:
        xs = [top + 500.0 + 1000.0 * i for i in range(10)]
        ys = [top + 500.0 + 1000.0 * j for j in range(7)]
        receivers = '[receivers]\ncomponents = ["p"]\n\n# 200 x 140 at the water\'s surface, every 50 m, a line along x at each y\n'
        receivers += "\n".join(
            f"[[receivers.line]]\nfrom = [{top:.1f}, {top + 50.0 * j:.1f}, {top:.1f}]\n"
            f"to = [{top + 50.0 * 199:.1f}, {top + 50.0 * j:.1f}, {top:.1f}]\ncount = 200\n"
            for j in range(140))
    sources = "\n".join(
        f'[[source]]\nposition = [{x:.1f}, {y:.1f}, {top:.1f}]\nexplosion = 1e9\n'
        f'wavelet = {{ kind = "ricker", frequency = {F0} }}\n'
        for y in ys for x in xs)
    return sources + "\n" + receivers


for dim in ("2d", "3d"):
    h, head, files = grid(dim)
    body = survey(dim, h)
    with open(os.path.join(here, f"true-{dim}.toml"), "w") as f:
        f.write(HEADER[dim] + f"""# The truth, for the observed traces:
#   vibe-rations run --shots examples/overthrust-l2/true-{dim}.toml --out out/overthrust-l2/observed-{dim}
""" + head + f"""
[model.files]
vp = "{files}/vp.npy"
vs = "{files}/vs.npy"
rho = "{files}/rho.npy"

""" + body + f"""
[output]
dir = "out/overthrust-l2/true-{dim}"
""")
    with open(os.path.join(here, f"start-{dim}.toml"), "w") as f:
        f.write(HEADER[dim] + f"""# The start, a laterally invariant linear v(z) (make_model.py), and L-BFGS on vp:
#   vibe-rations invert examples/overthrust-l2/start-{dim}.toml
#   python3 examples/overthrust-l2/vp_error.py out/overthrust-l2/start-{dim}/iterations examples/overthrust-l2/{files}/vp.npy
""" + head + f"""
[model.files]
vp = "{files}-start/vp.npy"
vs = "{files}-start/vs.npy"
rho = "{files}-start/rho.npy"

""" + body + f"""
[output]
dir = "out/overthrust-l2/start-{dim}"
""" + INVERSION[dim])
