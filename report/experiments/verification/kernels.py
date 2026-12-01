#!/usr/bin/env python3
"""Draws the S wave's kernel of vs on the plane through source and receiver, on the coarsest
grid, for the report's verification section: the solver's, the exact one at the nodes, and
the solver's differences from the exact one at the nodes and as the grid samples the model,
from what `by_grid_spacing` of tests/gradient_accuracy.rs leaves in the raw directory.

    python3 report/experiments/verification/kernels.py <raw directory> <data directory>
"""

import csv
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])

# Each node is a square of pixels, so that LaTeX doesn't blur the picture.
SCALE = 4
# The differences are enlarged by these factors to show on the kernels' own scale.
DIFFERENCE = 10
SAMPLED = 100

with open(raw / "plane-S.csv", newline="") as f:
    points = [{k: float(v) for k, v in row.items()} for row in csv.DictReader(f)]
xs = sorted({p["x"] for p in points})
ys = sorted({p["y"] for p in points}, reverse=True)  # the first row on top
at = {(p["x"], p["y"]): p for p in points}


def field(value) -> list[list[float]]:
    """A picture of `value`, 0 where the kernels are left out (near source and receiver)."""
    return [
        [value(at[x, y]) if at[x, y]["compared"] else 0.0 for x in xs] for y in ys
    ]


# The kernels are already over the exact one's largest magnitude among the compared points,
# so every panel shares the scale from -1 to 1.
panels = {
    "solver": lambda p: p["solver"],
    "exact": lambda p: p["exact"],
    "difference": lambda p: DIFFERENCE * (p["solver"] - p["exact"]),
    "difference-sampled": lambda p: SAMPLED * (p["solver"] - p["sampled"]),
}
for name, value in panels.items():
    reportlib.write_png(data / f"plane-S-{name}.png", field(value), -1.0, 1.0, "diverging", SCALE)

# The factors join what the test wrote, so the text and the figure quote them.
path = data / "values.json"
values = json.loads(path.read_text())
values["plane_difference_factor"] = DIFFERENCE
values["plane_sampled_factor"] = SAMPLED
values["plane_points"] = len(points)

# How much stronger the solver's kernel is than the exact one sampled alike, on the line
# between source and receiver, outside the circles left out around them.
inside = values["source_offset"] + values["left_out_radius"]
outside = values["receiver_offset"] - values["left_out_radius"]
excess = [
    100 * (p["solver"] / p["sampled"] - 1)
    for p in points
    if p["y"] == 0 and p["compared"] and inside < p["x"] < outside
]
values["plane_path_excess_least_percent"] = min(excess)
values["plane_path_excess_most_percent"] = max(excess)
reportlib.write_values(data, values)
