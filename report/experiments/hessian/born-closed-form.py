#!/usr/bin/env python3
"""Reduces the 3D case `coarse` of studies/hessian_matrix.rs to one node's Born traces beside
a point scatterer's closed form, and each node's misfit down the column.

    python3 report/experiments/hessian/born-closed-form.py <the runs' directory> <data directory>

The case writes the Born gathers of every node of the column (`jacobian.npy`: a row a node and
parameter, vp's nodes first, then vs's and rho's; in a row the receivers' traces one after
another) and the closed form's in the same layout (`jacobian_exact.npy`), with each row's
misfit against it (`born_misfit.f64`, NaN above the depth the closed form is compared from).
"""

import array
import math
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)

# The survey (studies/hessian_matrix.rs): pressure receivers across the box at the source's
# depth, one a grid spacing, and the source above the box's middle.
BOX = 1000.0
PARAMETERS = ("vp", "vs", "rho")
# The node and receiver shown: the node halfway down the box, and the receiver 200 m to the
# side of the source.
NODE_DEPTH = 500.0
OFFSET = 200.0
# The differences are a few parts in ten thousand of the peak: enlarged so that they show.
ENLARGED = 500
# From here down, five nodes or more below the source and the receivers, as in
# hessian/between-nodes: nearer them the point scatterer's field changes faster than the
# coarse grid can hold.
CLOSED_FROM = 140.0


def f64(path: Path) -> list[float]:
    values = array.array("d")
    values.frombytes(path.read_bytes())
    if sys.byteorder != "little":
        values.byteswap()
    return list(values)


d = raw / "coarse" / "block"
depths = f64(d / "depths.f64")
times = f64(d / "times.f64")
n, samples = len(depths), len(times)
spacing = depths[1] - depths[0]
(rows, length), born = reportlib.load_npy(d / "jacobian.npy")
_, exact = reportlib.load_npy(d / "jacobian_exact.npy")
assert rows == 3 * n and length % samples == 0, "a row a node and parameter, whole traces"
receivers = length // samples
misfits = f64(d / "born_misfit.f64")

node = min(range(n), key=lambda i: abs(depths[i] - NODE_DEPTH))
receiver = round((BOX / 2 + OFFSET) / spacing)
assert 0 <= receiver < receivers


def trace(values: array.array, p: int) -> list[float]:
    at = (p * n + node) * length + receiver * samples
    return list(values[at : at + samples])


def relative(a: list[float], b: list[float]) -> float:
    return math.sqrt(sum((x - y) ** 2 for x, y in zip(a, b)) / sum(y * y for y in b))


# Each parameter's traces over the closed form's peak, and their difference enlarged.
columns: dict[str, list[float]] = {"t": times}
values: dict[str, object] = {}
for p, name in enumerate(PARAMETERS):
    got, want = trace(born, p), trace(exact, p)
    peak = max(abs(v) for v in want)
    columns[name] = [v / peak for v in got]
    columns[f"{name}_exact"] = [v / peak for v in want]
    columns[f"{name}_difference"] = [ENLARGED * (a - b) / peak for a, b in zip(got, want)]
    values[f"{name}_trace_percent"] = 100 * relative(got, want)
    values[f"{name}_gather_percent"] = 100 * misfits[p * n + node]
header = list(columns)
reportlib.write_csv(data / "traces.csv", header, zip(*(columns[c] for c in header)))

# Each node's whole gather against the closed form, down the column.
first = next(i for i, z in enumerate(depths) if z >= CLOSED_FROM)
compared = [i for i in range(n) if math.isfinite(misfits[i])]
reportlib.write_csv(
    data / "misfits.csv",
    ["depth", *PARAMETERS],
    ([depths[i], *(misfits[p * n + i] for p in range(3))] for i in compared),
)
for p, name in enumerate(PARAMETERS):
    part = misfits[p * n + first : (p + 1) * n]
    values[f"{name}_median_percent"] = 100 * statistics.median(part)
    values[f"{name}_worst_percent"] = 100 * max(part)
    values[f"{name}_closest_percent"] = 100 * misfits[p * n + first]
# Nearer the source and the receivers, where the closed form is compared but not trusted.
values["near_worst_percent"] = 100 * max(
    misfits[p * n + i] for p in range(3) for i in compared if i < first
)

values |= {
    "node_depth": depths[node],
    "offset": OFFSET,
    "spacing": spacing,
    "closed_from": depths[first],
    "compared_from": depths[compared[0]],
    "column_to": depths[-1],
    "enlarged": ENLARGED,
}
reportlib.write_values(data, values)
