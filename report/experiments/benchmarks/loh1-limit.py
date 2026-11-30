#!/usr/bin/env python3
"""What the solver's LOH.1 traces tend to as the spacing goes to zero, from the two finest
grids of benchmarks/loh1-fine: their traces extrapolated in the spacing, the extrapolation's
misfit to the reference, and how much larger than the reference the traces are.

    python3 report/experiments/benchmarks/loh1-limit.py <loh1-fine's data directory> <data directory>
"""

import csv
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

fine, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)
with (fine / "traces.csv").open() as file:
    rows = list(csv.DictReader(file))
with (fine / "grids.csv").open() as file:
    spacing = {row["run"]: float(row["h"]) for row in csv.DictReader(file)}
coarse, finest = sorted(spacing, key=spacing.get, reverse=True)


def column(name: str) -> list[float]:
    return [float(row[name]) for row in rows]


def l2(a: list[float], b: list[float]) -> float:
    return math.sqrt(sum((x - y) ** 2 for x, y in zip(a, b)) / sum(y * y for y in b))


def excess(trace: list[float], exact: list[float]) -> float:
    """How much larger than the reference the trace is, in percent: the least-squares
    factor that scales the reference onto it, less one."""
    return 100 * (sum(x * y for x, y in zip(trace, exact)) / sum(y * y for y in exact) - 1)


values = {"coarse": spacing[coarse], "finest": spacing[finest]}
for key in ("r", "t", "v"):
    exact, a, b = column(f"exact_{key}"), column(f"{coarse}_{key}"), column(f"{finest}_{key}")
    values[f"finest_l2_{key}"] = 100 * l2(b, exact)
    values[f"finest_excess_{key}"] = excess(b, exact)
    values[f"between_l2_{key}"] = 100 * l2(a, b)
    # An error of order p in the spacing leaves the limit at b + (b - a) / (ratio^p - 1).
    for order in (1, 2):
        weight = 1 / ((spacing[coarse] / spacing[finest]) ** order - 1)
        limit = [y + weight * (y - x) for x, y in zip(a, b)]
        values[f"order{order}_l2_{key}"] = 100 * l2(limit, exact)
        values[f"order{order}_excess_{key}"] = excess(limit, exact)
reportlib.write_values(data, values)
print(values)
