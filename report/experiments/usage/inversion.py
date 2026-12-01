#!/usr/bin/env python3
"""Reduces the tutorial's gradient and inversion to what the report shows: the misfit by
iteration, sections of the gradient, of the true model and of the inverted one through the
sphere, a profile down through its middle, and the runs' facts.

    python3 report/experiments/usage/inversion.py <the runs' directory> <data directory>
"""

import json
import math
import sys
import tomllib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
truth = tomllib.loads((raw / "truth.toml").read_text())
start = tomllib.loads((raw / "start.toml").read_text())
nx, ny, nz = start["grid"]["points"]
h = start["grid"]["spacing"]
layer = start["model"]["layer"][0]
sphere = truth["model"]["sphere"][0]
centre, radius = sphere["center"], sphere["radius"]


def inside(i: int, j: int, k: int) -> bool:
    """Whether a node is in the true model's sphere: `Model::fill_sphere`'s rule."""
    return sum((n * h - c) ** 2 for n, c in zip((i, j, k), centre)) <= radius**2


def at(values, i: int, j: int, k: int) -> float:
    return values[(k * ny + j) * nx + i]  # shape (nz, ny, nx), as the solver writes models


# Everything is shown on the plane of nodes next to the sphere's centre, and down the column
# of nodes next to it there.
j = int(centre[1] // h)
column = int(centre[0] // h)
width = start["boundary"]["pml_width"]
fixed = start["inversion"]["fixed_above"]

# --- The gradient ---------------------------------------------------------------------------
facts = json.loads((raw / "gradient" / "gradient.json").read_text())
(_, _, _), g = reportlib.load_npy(raw / "gradient" / "grad_vs.npy")
plane = [[at(g, i, j, k) for i in range(nx)] for k in range(nz)]
peak, peak_k, peak_i = max((abs(plane[k][i]), k, i) for k in range(nz) for i in range(nx))
# Next to the sources the gradient is tens of times larger than anywhere the inversion may
# change the model, and on its own scale the sphere would hardly show. So the picture's colours
# stop at the largest value at or below the fixed depth, outside the layers, and saturate above.
shown = max(
    abs(plane[k][i])
    for k in range(math.ceil(fixed / h), nz - width)
    for i in range(width, nx - width)
)
reportlib.write_png(data / "gradient_vs.png", plane, -shown, shown, "diverging", 8)
in_sphere = max(
    (abs(plane[k][i]), plane[k][i]) for k in range(nz) for i in range(nx) if inside(i, j, k)
)[1]

# --- The inversion --------------------------------------------------------------------------
log = json.loads((raw / "inverted" / "inversion.json").read_text())
first = log["starting_misfit"]
rows = [(0, first, 100.0, "", "")]
for it in log["iterations"]:
    rows.append((it["iteration"], it["misfit"], 100 * it["misfit"] / first, it["step"], it["trials"]))
reportlib.write_csv(data / "misfit.csv", ["iteration", "misfit", "percent", "step", "trials"], rows)

values = {}
profile = [[k * h] for k in range(nz)]
for name in ("vp", "vs"):
    (_, _, _), m = reportlib.load_npy(raw / "inverted" / f"{name}.npy")
    m0 = layer[name]
    contrast = sphere[name] / m0 - 1
    true = [[contrast if inside(i, j, k) else 0.0 for i in range(nx)] for k in range(nz)]
    found = [[at(m, i, j, k) / m0 - 1 for i in range(nx)] for k in range(nz)]
    largest = max(abs(v) for row in found for v in row)
    if name == "vs":
        # Each against its own largest change: the inverted model's is a fraction of the
        # true one's, and on the true model's scale it would hardly show.
        # Models in viridis, on a range centred on zero, so that an unchanged node has the
        # same colour in both pictures.
        reportlib.write_png(data / "vs_true.png", true, -contrast, contrast, "viridis", 8)
        reportlib.write_png(data / "vs_inverted.png", found, -largest, largest, "viridis", 8)
    for k in range(nz):
        profile[k] += [100 * true[k][column], 100 * found[k][column]]
    # How far the model still is from the truth, as a fraction of how far the start was, over
    # every node; and the change at the nodes of the sphere.
    left = far = 0.0
    changes = []
    for k in range(nz):
        for jj in range(ny):
            for i in range(nx):
                target = sphere[name] if inside(i, jj, k) else m0
                left += (at(m, i, jj, k) - target) ** 2
                far += (m0 - target) ** 2
                if inside(i, jj, k):
                    changes.append(at(m, i, jj, k) / m0 - 1)
    values |= {
        f"{name}_start": m0,
        f"{name}_sphere": sphere[name],
        f"{name}_contrast_percent": 100 * contrast,
        f"{name}_error_percent": 100 * math.sqrt(left / far),
        f"{name}_sphere_mean_percent": 100 * sum(changes) / len(changes),
        f"{name}_largest_percent": 100 * largest,
    }
reportlib.write_csv(
    data / "profile.csv", ["z", "vp_true", "vp_inverted", "vs_true", "vs_inverted"], profile
)
# The largest changes of the other sign down that column, above and below the sphere: the side
# lobes of a band-limited picture.
above = min((row[4], row[0]) for row in profile if row[0] < centre[2])
below = min((row[4], row[0]) for row in profile if row[0] > centre[2])

run = json.loads((raw / "gradient" / "run.json").read_text())
last = log["iterations"][-1]
reportlib.write_values(
    data,
    values
    | {
        "nx": nx,
        "ny": ny,
        "nz": nz,
        "spacing": h,
        "steps": run["steps"],
        "dt_ms": run["dt"] * 1e3,
        "shots": len(start["source"]),
        "receivers": run["receivers"],
        "components": len(run["components"]),
        "frequency": start["source"][0]["wavelet"]["frequency"],
        "source_depth": start["source"][0]["position"][2],
        "source_1_x": start["source"][0]["position"][0],
        "source_2_x": start["source"][1]["position"][0],
        "source_y": start["source"][0]["position"][1],
        # The wavelengths at the wavelet's dominant frequency, to set beside the sphere's size.
        "p_wavelength": layer["vp"] / start["source"][0]["wavelet"]["frequency"],
        "s_wavelength": layer["vs"] / start["source"][0]["wavelet"]["frequency"],
        "sphere_diameter": 2 * radius,
        "pml_width": width,
        "duration": start["time"]["duration"],
        "sphere_x": centre[0],
        "sphere_y": centre[1],
        "sphere_z": centre[2],
        "sphere_radius": radius,
        "sphere_nodes": sum(inside(i, jj, k) for k in range(nz) for jj in range(ny) for i in range(nx)),
        "plane_y": j * h,
        # The circle in which the pictures' plane cuts the sphere.
        "sphere_plane_radius": math.sqrt(radius**2 - (j * h - centre[1]) ** 2),
        "column_x": column * h,
        # The pictures' extent: a node's square reaches half a spacing beyond it.
        "image_xmin": -h / 2,
        "image_xmax": (nx - 1) * h + h / 2,
        "image_zmin": -h / 2,
        "image_zmax": (nz - 1) * h + h / 2,
        "fixed_above": fixed,
        "vs_lobe_above_percent": above[0],
        "vs_lobe_above_z": above[1],
        "vs_lobe_below_percent": below[0],
        "vs_lobe_below_z": below[1],
        # Where the absorbing layers begin, midway between their first node and the last
        # one outside them.
        "layers_x_low": (width - 0.5) * h,
        "layers_x_high": (nx - width - 0.5) * h,
        "layers_z": (nz - width - 0.5) * h,
        "gradient_misfit": facts["misfit"],
        "gradient_vs_peak": peak,
        "gradient_vs_peak_x": peak_i * h,
        "gradient_vs_peak_z": peak_k * h,
        # The gradient's largest value at the sphere's nodes, signed, against that peak.
        "gradient_vs_sphere_percent": 100 * in_sphere / peak,
        # How far the picture's colours reach, against the peak; and the sphere's value on
        # the picture's scale.
        "gradient_vs_shown_percent": 100 * shown / peak,
        "gradient_vs_peak_over_shown": peak / shown,
        "gradient_vs_sphere_shown": in_sphere / shown,
        "forward_memory_mib": run["memory_bytes"] / 2**20,
        "gradient_memory_mib": facts["memory_bytes"] / 2**20,
        "gradient_checkpoint_every": facts["checkpoint_every"],
        "gradient_receivers_next_to_layers": facts["receivers_next_to_layers"],
        "unknowns": log["unknowns"],
        "iterations": len(log["iterations"]),
        "starting_misfit": first,
        "final_misfit": last["misfit"],
        "final_percent": 100 * last["misfit"] / first,
        "first_percent": 100 * log["iterations"][0]["misfit"] / first,
        "inversion_memory_mib": log["memory_bytes"] / 2**20,
        "misfit": log["settings"]["misfit"],
        "lbfgs_memory": log["settings"]["memory"],
    },
)
