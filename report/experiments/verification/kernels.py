#!/usr/bin/env python3
"""Draws the S wave's kernel of vs on the plane through source and receiver, on the coarsest
grid, for the report's verification section: the solver's, the exact one at the nodes, and
the solver's differences from the exact one at the nodes and as the grid samples the model,
from what `by_grid_spacing` of studies/gradient_accuracy.rs leaves in the raw directory.

    python3 report/experiments/verification/kernels.py <raw directory> <data directory>
"""

import csv
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])

# Pixels across a node's spacing. Between the nodes the pictures are interpolated, by
# Catmull-Rom cubics along each axis, so that the plane's waves read as waves and not as the
# grid's squares.
PIXELS_PER_NODE = 10
# The differences are enlarged by these factors to show on the kernels' own scale.
DIFFERENCE = 10
SAMPLED = 100

with open(raw / "plane-S.csv", newline="") as f:
    points = [{k: float(v) for k, v in row.items()} for row in csv.DictReader(f)]
xs = sorted({p["x"] for p in points})
ys = sorted({p["y"] for p in points}, reverse=True)  # the first row on top
at = {(p["x"], p["y"]): p for p in points}


def nodes(value) -> list[list[float]]:
    """`value` at the nodes, the first row on top. Where the kernels are left out, near the
    source and the receiver, a node takes its nearest compared node's value, so that the
    singular kernels there don't leak into the interpolation outside the circles."""
    compared = [(x, y) for x in xs for y in ys if at[x, y]["compared"]]
    fill = {}
    for x in xs:
        for y in ys:
            if not at[x, y]["compared"]:
                fill[x, y] = min(compared, key=lambda c: (c[0] - x) ** 2 + (c[1] - y) ** 2)
    return [[value(at[fill.get((x, y), (x, y))]) for x in xs] for y in ys]


def cubic(row: list[float], u: float) -> float:
    """Catmull-Rom's cubic through `row` at the fractional index `u`, the ends repeated."""
    i = min(max(int(u), 0), len(row) - 2)
    t = u - i
    p0, p1, p2, p3 = (row[min(max(j, 0), len(row) - 1)] for j in (i - 1, i, i + 1, i + 2))
    return p1 + 0.5 * t * (p2 - p0 + t * (2 * p0 - 5 * p1 + 4 * p2 - p3
                                          + t * (3 * (p1 - p2) + p3 - p0)))


def field(value) -> list[list[float]]:
    """A picture of `value` over the plane, its pixels' centres spread evenly between the
    outermost nodes' positions, as the figure's axes take them, and 0 inside the circles."""
    grid = nodes(value)
    dx = xs[1] - xs[0]
    width = (len(xs) - 1) * PIXELS_PER_NODE
    height = (len(ys) - 1) * PIXELS_PER_NODE
    across = [(i + 0.5) / width * (len(xs) - 1) for i in range(width)]
    down = [(j + 0.5) / height * (len(ys) - 1) for j in range(height)]
    rows = [[cubic(row, u) for u in across] for row in grid]
    columns = [[cubic(column, v) for v in down] for column in zip(*rows)]
    source, receiver, radius = (values[k] for k in
                                ("source_offset", "receiver_offset", "left_out_radius"))
    picture = []
    for j, v in enumerate(down):
        y = ys[0] - v * dx
        line = []
        for i, u in enumerate(across):
            x = xs[0] + u * dx
            near = min((x - source) ** 2, (x - receiver) ** 2) + y * y < radius**2
            line.append(0.0 if near else columns[i][j])
        picture.append(line)
    return picture



# The factors join what the test wrote, so the text and the figure quote them.
path = data / "values.json"
values = json.loads(path.read_text())

# The kernels are already over the exact one's largest magnitude among the compared points,
# so every panel shares the scale from -1 to 1.
panels = {
    "solver": lambda p: p["solver"],
    "exact": lambda p: p["exact"],
    "difference": lambda p: DIFFERENCE * (p["solver"] - p["exact"]),
    "difference-sampled": lambda p: SAMPLED * (p["solver"] - p["sampled"]),
}
for name, value in panels.items():
    reportlib.write_png(data / f"plane-S-{name}.png", field(value), -1.0, 1.0, "diverging")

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
