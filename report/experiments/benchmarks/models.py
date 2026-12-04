#!/usr/bin/env python3
"""Draws Marmousi2 as the solver's grid holds it, for the report's pictures of the models:
the sections `just marmousi2` makes at 25 m (examples/marmousi2/25m and 25m-smooth), as small
PNGs in viridis, the report's colour map for models, with a depth profile through the middle of the central part.

    python3 report/experiments/benchmarks/models.py <data directory>
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
MODELS = ROOT / "examples/marmousi2"
SPACING = 25.0
# Where the depth profile is taken: the middle of the central 6 km.
PROFILE_X = 9000.0

data = Path(sys.argv[1])
data.mkdir(parents=True, exist_ok=True)
values = {"spacing": SPACING, "profile_x": PROFILE_X}
fields = {}
for name, directory, field in [
    ("vp", "25m", "vp"),
    ("vs", "25m", "vs"),
    ("rho", "25m", "rho"),
    ("vp_start", "25m-smooth", "vp"),
    ("vs_start", "25m-smooth", "vs"),
]:
    path = MODELS / directory / f"{field}.npy"
    if not path.exists():
        sys.exit(f"{path} is missing: `just marmousi2` makes it")
    (nz, nx), flat = reportlib.load_npy(path)
    fields[name] = [flat[k * nx : (k + 1) * nx] for k in range(nz)]
values.update({"nx": nx, "nz": nz, "extent_x": (nx - 1) * SPACING, "extent_z": (nz - 1) * SPACING})

# A start shares its field's colour scale, so the two pictures compare.
for name, rows in fields.items():
    scale = fields[name.removesuffix("_start")]
    lo, hi = min(map(min, scale)), max(map(max, scale))
    reportlib.write_png(data / f"marmousi2_{name}.png", rows, lo, hi, "viridis")
    if not name.endswith("_start"):
        values[f"{name}_min"], values[f"{name}_max"] = lo, hi

# The water's depth, and the slowest S wave in the solid: what sets the grid.
column = round(PROFILE_X / SPACING)
solid = [v for row in fields["vs"] for v in row if v > 0.0]
values["vs_min_solid"] = min(solid)
values["seafloor_depth"] = SPACING * next(k for k in range(nz) if fields["vs"][k][column] > 0.0)
reportlib.write_csv(
    data / "profile.csv",
    ["z", "vp", "vs", "rho", "vp_start", "vs_start"],
    (
        [k * SPACING] + [fields[f][k][column] for f in ("vp", "vs", "rho", "vp_start", "vs_start")]
        for k in range(nz)
    ),
)
reportlib.write_values(data, values)
