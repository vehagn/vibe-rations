#!/usr/bin/env python3
"""Reduces the Hessian between the nodes of a column about a small inclusion
(studies/hessian_matrix.rs, `trials_inclusion`) to what the report shows: the second-order part
between nodes at least two apart, as pictures on 10 m and 5 m grids at 8 Hz and 32 Hz, and
where along the column it lies.

    python3 report/experiments/hessian/inclusion.py <the runs' directory> <data directory>

The test writes every matrix in vp, vs, rho order, a parameter's nodes together; row: the
gradient's parameter and node, column: the changed one's. Grids of different spacings are
compared as densities, X_ab dt/h^4 between different nodes (hessian/between-nodes.py).
"""

import array
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)

PARAMETERS = ("vp", "vs", "rho")
# The survey (studies/hessian_matrix.rs, TRIAL_INCLUSION): the inclusion's depth below the box's
# top, its width, the source's depth, and the cases by frequency and spacing.
INCLUSION = 500.0
WIDTH = 12.0
SOURCE_DEPTH = 30.0
CASES = {
    (8, 10.0): "inclusion8-h10",
    (8, 5.0): "inclusion8-h5",
    (32, 10.0): "inclusion32-h10",
    (32, 5.0): "inclusion32-h5",
}
# Nodes this close to the inclusion count as at it: half the P wavelength at 8 Hz is 94 m, and
# the inclusion's echo spreads over about a quarter of it either way.
NEAR = 60.0
# The pictures' colours stop at this fraction of the finer grid's largest entry, so that the
# lines away from the inclusion show. A coarse grid whose largest entry is above the finer
# grid's (at 32 Hz, 31 times) is drawn over its own largest instead: on the finer grid's
# scale it was all at the colours' ends.
CLIP = 0.5


def f64(path: Path) -> list[float]:
    values = array.array("d")
    values.frombytes(path.read_bytes())
    if sys.byteorder != "little":
        values.byteswap()
    return list(values)


class Block:
    """A case's second-order part between nodes at least two apart, as densities."""

    def __init__(self, case: str, h: float):
        d = raw / "trials" / case / "block"
        self.depths = f64(d / "depths.f64")
        self.n = n = len(self.depths)
        self.side = side = 3 * n
        hessian = f64(d / "hessian.f64")
        gauss_newton = f64(d / "gauss_newton.f64")
        times = f64(d / "times.f64")
        scale = (times[1] - times[0]) / h**4
        self.second = [
            (hessian[i] - gauss_newton[i]) * scale if abs(i // side % n - i % side % n) >= 2 else 0.0
            for i in range(side * side)
        ]

    def rows(self) -> list[list[float]]:
        s = self.side
        return [self.second[r * s : (r + 1) * s] for r in range(s)]

    def entries(self):
        """(row's parameter, its depth, column's parameter, its depth, value)."""
        n, s, z = self.n, self.side, self.depths
        for r in range(s):
            for c in range(s):
                yield r // n, z[r % n], c // n, z[c % n], self.second[r * s + c]


def norm(values) -> float:
    return math.sqrt(sum(v * v for v in values))


def cosine(x, y) -> float:
    return sum(a * b for a, b in zip(x, y)) / (norm(x) * norm(y))


def relative(x, ref) -> float:
    return norm([a - b for a, b in zip(x, ref)]) / norm(ref)


def where(b: Block) -> dict:
    """How the energy of the second-order part between nodes falls: with one node at the
    inclusion and the other above it, or below it; and, on the lines above it, by the
    parameter of the node above and of the node at the inclusion."""
    total = above = below = 0.0
    upper = [0.0, 0.0, 0.0]
    at = [0.0, 0.0, 0.0]
    for p, za, q, zb, v in b.entries():
        e = v * v
        total += e
        at_a, at_b = abs(za - INCLUSION) <= NEAR, abs(zb - INCLUSION) <= NEAR
        if (at_a and zb < za) or (at_b and za < zb):
            above += e
            # Away from the inclusion's own neighbourhood, which parameter the upper node is.
            if at_a and zb < za - NEAR:
                upper[q] += e
                at[p] += e
            elif at_b and za < zb - NEAR:
                upper[p] += e
                at[q] += e
        elif (at_a and zb > za) or (at_b and za > zb):
            below += e
    lines = sum(upper)
    out = {"above_percent": 100 * above / total, "below_percent": 100 * below / total}
    for i, name in enumerate(PARAMETERS):
        out[f"upper_{name}_percent"] = 100 * upper[i] / lines
        out[f"at_{name}_percent"] = 100 * at[i] / lines
    return out


values = {
    "inclusion_depth": INCLUSION,
    "inclusion_width": WIDTH,
    "source_depth": SOURCE_DEPTH,
    "near": NEAR,
    "clip": CLIP,
}
blocks = {key: Block(case, key[1]) for key, case in CASES.items()}
first = blocks[(8, 10.0)]
values |= {
    "column_from": first.depths[0],
    "column_to": first.depths[-1],
    "column_step": first.depths[1] - first.depths[0],
    "nodes": first.n,
}

for f in (8, 32):
    coarse, fine = blocks[(f, 10.0)], blocks[(f, 5.0)]
    top = max(abs(v) for v in fine.second)
    for h, b in ((10, coarse), (5, fine)):
        scale = max(top, max(abs(v) for v in b.second))
        reportlib.write_png(
            data / f"second-{f}hz-h{h}.png", b.rows(), -CLIP * scale, CLIP * scale, "diverging", 2
        )
        for key, v in where(b).items():
            values[f"f{f}_h{h}_{key}"] = v
    values[f"f{f}_h10_cosine"] = cosine(coarse.second, fine.second)
    values[f"f{f}_h10_relative"] = relative(coarse.second, fine.second)
    values[f"f{f}_h10_peak_over_h5"] = max(abs(v) for v in coarse.second) / top

reportlib.write_values(data, values)
