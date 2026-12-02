#!/usr/bin/env python3
"""This solver's LOH.1 traces beside SW4's, from the committed data of benchmarks/loh1,
loh1-fine, loh1-sw4 and loh1-sw4-fine: how far apart the two codes are on comparable grids
and in their limits, and how much larger than the reference each is; and SW4's runs in one
table for the report.

    python3 report/experiments/benchmarks/loh1-codes.py <data directory of benchmarks> <data directory>

All traces are at the reference's times, every other sample, as the experiments keep them.
A distance between two traces is the root of their summed squared difference over that of
the reference, so that it reads as the misfits to the reference do.
"""

import csv
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

benchmarks, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)
PARTS = ("r", "t", "v")
# No wave reaches the last station before this time (s): 10.2 km from the source at the
# half-space's 6000 m/s is 1.70 s, after the moment rate's rise about 0.18 s in.
QUIET = 1.8


def table(experiment: str) -> dict[str, list[float]]:
    with (benchmarks / experiment / "traces.csv").open() as file:
        rows = list(csv.DictReader(file))
    return {name: [float(row[name]) for row in rows] for name in rows[0]}


traces = {}
for experiment in ("loh1", "loh1-fine", "loh1-sw4", "loh1-sw4-fine"):
    columns = table(experiment)
    if traces and columns["t"] != traces["t"]:
        sys.exit(f"{experiment}'s times differ from the others'")
    traces.update(columns)


def distance(a: list[float], b: list[float], exact: list[float]) -> float:
    return 100 * math.sqrt(sum((x - y) ** 2 for x, y in zip(a, b)) / sum(y * y for y in exact))


def excess(trace: list[float], exact: list[float]) -> float:
    """How much larger than the reference the trace is, in percent: the least-squares
    factor that scales the reference onto it, less one."""
    return 100 * (sum(x * y for x, y in zip(trace, exact)) / sum(y * y for y in exact) - 1)


def limit(coarse: list[float], fine: list[float], ratio: float, order: int) -> list[float]:
    """Richardson's extrapolation of two grids' traces, for an error of that order."""
    weight = 1 / (ratio**order - 1)
    return [y + weight * (y - x) for x, y in zip(coarse, fine)]


values = {}
for key in PARTS:
    exact = traces[f"exact_{key}"]
    run = {name: traces[f"{name}_{key}"] for name in ("h50", "h33", "h25", "s50", "m50", "m25")}
    # This solver's limit as benchmarks/loh1-limit takes it (second order, 33.3 and 25 m),
    # and SW4's from its two refined grids, for errors of second and of fourth order.
    ours = limit(run["h33"], run["h25"], 4 / 3, 2)
    sw4 = {order: limit(run["m50"], run["m25"], 2, order) for order in (2, 4)}
    pairs = {
        "h50_s50": (run["h50"], run["s50"]),
        "h50_m50": (run["h50"], run["m50"]),
        "h25_m25": (run["h25"], run["m25"]),
        "limits": (ours, sw4[2]),
        "limits4": (ours, sw4[4]),
    }
    for name, (a, b) in pairs.items():
        values[f"{name}_{key}"] = distance(a, b, exact)
    values[f"m25_between_{key}"] = distance(run["m50"], run["m25"], exact)
    for name, trace in {
        "h25": run["h25"],
        "m25": run["m25"],
        "ours_limit": ours,
        "sw4_limit": sw4[2],
        "sw4_limit4": sw4[4],
    }.items():
        values[f"{name}_l2_{key}"] = distance(trace, exact, exact)
        values[f"{name}_excess_{key}"] = excess(trace, exact)
# What the reference holds before any wave can arrive: its share of the reference's norm,
# and its largest value over the reference's peak; and the codes' largest value there.
quiet = [i for i, t in enumerate(traces["t"]) if t < QUIET]
for key in PARTS:
    exact = traces[f"exact_{key}"]
    peak = max(abs(x) for x in exact)
    values[f"quiet_l2_{key}"] = 100 * math.sqrt(
        sum(exact[i] ** 2 for i in quiet) / sum(x * x for x in exact)
    )
    values[f"quiet_peak_{key}"] = 100 * max(abs(exact[i]) for i in quiet) / peak
    for name in ("h25", "m25"):
        values[f"{name}_quiet_peak_{key}"] = (
            100 * max(abs(traces[f"{name}_{key}"][i]) for i in quiet) / peak
        )
values["quiet"] = QUIET


def runs(experiment: str) -> dict[str, dict[str, str]]:
    """An SW4 experiment's runs.csv by run. Its labels may hold commas, which no CSV reader
    here takes apart, so a row is its run, then the last fields by the header's numbers."""
    header, *lines = (benchmarks / experiment / "runs.csv").read_text().splitlines()
    names = header.split(",")[2:]
    table = {}
    for line in lines:
        fields = line.split(",")
        table[fields[0]] = dict(zip(names, fields[len(fields) - len(names) :]))
    return table


# SW4's runs for the report's table, coarsest first and without the labels.
sw4_runs = runs("loh1-sw4") | runs("loh1-sw4-fine")
order = ("s100", "wide100", "s50", "m50", "m25")
columns = ["h", "mpoints", "steps", "gib", "seconds"]
columns += [f"{m}_{k}" for m in ("l2", "em", "pm") for k in PARTS]
reportlib.write_csv(
    data / "sw4-runs.csv",
    ["run", *columns],
    ([name, *(sw4_runs[name][c] for c in columns)] for name in order),
)
for name in list(values):
    stem = name[:-2]
    if name.endswith("_r") and all(f"{stem}_{key}" in values for key in PARTS):
        values[f"{stem}_mean"] = sum(values[f"{stem}_{key}"] for key in PARTS) / 3
reportlib.write_values(data, values)

# The curves of the figure: the reference, both codes on their finest grids, and each
# code's difference from the reference.
header = ["t"]
columns = [traces["t"]]
for key in PARTS:
    exact = traces[f"exact_{key}"]
    header += [f"exact_{key}", f"h25_{key}", f"m25_{key}", f"h25_diff_{key}", f"m25_diff_{key}"]
    columns += [
        exact,
        traces[f"h25_{key}"],
        traces[f"m25_{key}"],
        [x - y for x, y in zip(traces[f"h25_{key}"], exact)],
        [x - y for x, y in zip(traces[f"m25_{key}"], exact)],
    ]
reportlib.write_csv(data / "traces.csv", header, zip(*columns))
print({name: round(value, 2) for name, value in values.items()})
