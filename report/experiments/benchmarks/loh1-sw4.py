#!/usr/bin/env python3
"""LOH.1 run by a second code, SW4 (Sjögreen & Petersson 2012; examples/loh1/sw4.sh builds it),
against the same frequency–wavenumber reference as examples/loh1.toml.

    python3 report/experiments/benchmarks/loh1-sw4.py run <raw> <variant>
    python3 report/experiments/benchmarks/loh1-sw4.py reduce <raw> <data> <variant>...

`run` writes the variant's SW4 input into <raw>, runs it with mpirun on every core, and notes
how long that took. `reduce` measures the station 10 km from the epicentre against the
reference as loh1.py measures this solver's runs, and writes the misfits, SW4's traces at the
reference's times (every other sample, as loh1.py keeps them) and the values the report shows.

The inputs follow SW4's own (examples/scec/LOH.1-h50.in and loh.1-h50-mr.in at v3.0): the
layer and the half-space as blocks, a Gaussian moment rate of spread 0.06 s, the super-grid
damping layers outside the part of examples/loh1.toml's box that its absorbing layers leave
at 50 m, though 60 grid sizes thick rather than SW4's 30 (LAYER). SW4 records displacement, so a Gaussian moment function
there gives the velocity of a Gaussian moment rate here, which is what the reference holds.
On one grid SW4's input puts a node on the interface, with the moduli averaged harmonically
and the density arithmetically; with refinement the finer grid holds the layer, and the
interface is the grids' interface.
"""

import json
import math
import os
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import reportlib  # noqa: E402
from loh1 import SPREAD, WINDOW, Wavelets, envelope_and_phase, l2, reference  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
SW4 = ROOT / "data/loh1/sw4/optimize_mp/sw4"

# The test's geometry in this repository's frame (examples/loh1.toml): the part of its box
# inside the absorbing layers at 50 m, from CORNER, the source and the last station.
CORNER = (1000.0, 1000.0)
BOX = (10000.0, 12000.0, 4000.0)
SOURCE = (3000.0, 3000.0, 2000.0)
STATION = (9000.0, 11000.0)
# SW4's super-grid layers, in grid sizes of the coarsest grid, added outside BOX. SW4's default
# of 30 moved the station's traces by 1.0-1.7% (L2) from those of the box the test describes,
# at 100 and at 200 m alike, so it is the count that matters; 60 moved them by 0.02-0.03%,
# with BOX as the whole of examples/loh1.toml's box or as now.
LAYER = 60
# The record (s), a second longer than the window compared, as in examples/loh1.toml.
DURATION = 10.0

VARIANTS = {
    "s100": {"spacing": 100.0, "label": "100 m"},
    "s50": {"spacing": 50.0, "label": "50 m"},
    "m50": {"spacing": 100.0, "refine": True, "label": "50 m in the layer, 100 m below"},
    "m25": {"spacing": 50.0, "refine": True, "label": "25 m in the layer, 50 m below"},
    # The box the test describes, 36 x 38 x 17 km, as loh1.py's wide100.
    "wide100": {"spacing": 100.0, "wide": True, "label": "100 m: sides 15 km away"},
}


def geometry(variant: dict) -> tuple[tuple[float, float, float], tuple[float, float]]:
    """SW4's box and the shift from this repository's frame to SW4's."""
    h = variant["spacing"]
    if variant.get("wide"):
        # Sides 15 km from the source and the last station, 17 km deep, layers inside.
        return (36000.0, 38000.0, 17000.0), (15000.0 - SOURCE[0], 15000.0 - SOURCE[1])
    margin = LAYER * h
    return (
        (BOX[0] + 2 * margin, BOX[1] + 2 * margin, BOX[2] + margin),
        (margin - CORNER[0], margin - CORNER[1]),
    )


def configuration(name: str) -> str:
    variant = VARIANTS[name]
    h = variant["spacing"]
    (x, y, z), (dx, dy) = geometry(variant)
    lines = [
        f"# LOH.1 for SW4: report/experiments/benchmarks/loh1-sw4.py, variant {name}.",
        f"grid h={h:g} x={x:g} y={y:g} z={z:g}" + (" extrapolate=1" if variant.get("refine") else ""),
        f"time t={DURATION:g}",
        f"fileio path={name} verbose=1",
        f"supergrid gp={LAYER}",
    ]
    if variant.get("refine"):
        lines.append("refinement zmax=1000")
    lines += [
        "block vp=6000 vs=3464 rho=2700",
        "block vp=4000 vs=2000 rho=2600 z2=1000",
    ]
    if not variant.get("refine"):
        # The node on the interface, as SW4's own input sets it.
        lines.append("block vp=4630.76 vs=2437.56 rho=2650 z1=999 z2=1001")
    lines += [
        f"source x={SOURCE[0] + dx:g} y={SOURCE[1] + dy:g} z={SOURCE[2]:g} mxy=1e18 "
        f"t0={6 * SPREAD:g} freq={1 / SPREAD:.6f} type=Gaussian",
        f"rec x={STATION[0] + dx:g} y={STATION[1] + dy:g} z=0 file=sta10 usgsformat=1 sacformat=0",
    ]
    return "\n".join(lines) + "\n"


def run(raw: Path, name: str) -> None:
    if not SW4.exists():
        sys.exit(f"{SW4} is missing: run examples/loh1/sw4.sh")
    directory = raw / name
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "loh1.in").write_text(configuration(name))
    ranks = int(os.environ.get("SW4_RANKS", os.cpu_count() or 1))
    command = ["mpirun", "--oversubscribe", "-np", str(ranks), str(SW4), "loh1.in"]
    environment = dict(os.environ, OMP_NUM_THREADS="1")
    if os.geteuid() == 0:
        environment.update(OMPI_ALLOW_RUN_AS_ROOT="1", OMPI_ALLOW_RUN_AS_ROOT_CONFIRM="1")
    start = time.monotonic()
    with open(directory / "sw4.log", "w") as log:
        # The ranks' largest resident sets, sampled while SW4 runs.
        process = subprocess.Popen(command, cwd=directory, env=environment, stdout=log, stderr=log)
        peak = 0
        while process.poll() is None:
            peak = max(peak, resident_bytes(process.pid))
            time.sleep(2)
    if process.returncode:
        sys.exit(f"SW4 failed on {name}: see {directory / 'sw4.log'}")
    seconds = time.monotonic() - start
    (directory / "facts.json").write_text(
        json.dumps({"seconds": round(seconds, 1), "ranks": ranks, "resident_bytes": peak}) + "\n"
    )


def resident_bytes(parent: int) -> int:
    """The summed resident memory of a process's descendants (mpirun's ranks)."""
    children = {}
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                fields = (entry / "stat").read_text().rsplit(")", 1)[1].split()
                children.setdefault(int(fields[1]), []).append(int(entry.name))
            except (OSError, IndexError):
                pass
    total, stack = 0, list(children.get(parent, []))
    while stack:
        pid = stack.pop()
        stack += children.get(pid, [])
        try:
            for line in Path(f"/proc/{pid}/status").read_text().splitlines():
                if line.startswith("VmRSS:"):
                    total += int(line.split()[1]) * 1024
        except OSError:
            pass
    return total


def station(directory: Path, dt: float, count: int) -> dict[str, list[float]]:
    """SW4's displacement at the station, turned to radial and transverse about the epicentre
    and interpolated to the reference's times; z points down in both codes."""
    rows = [
        [float(x) for x in line.split()]
        for line in (directory / directory.name / "sta10.txt").read_text().splitlines()
        if line.strip() and not line.startswith("#")
    ]
    times = [row[0] for row in rows]
    samples, first = len(rows), times[0]
    interval = (times[-1] - first) / (samples - 1)
    turned = {
        "r": [0.6 * row[1] + 0.8 * row[2] for row in rows],
        "t": [-0.8 * row[1] + 0.6 * row[2] for row in rows],
        "v": [row[3] for row in rows],
    }

    def cubic(series: list[float], t: float) -> float:
        x = (t - first) / interval
        i = min(max(math.floor(x), 1), samples - 3)
        u = x - i
        return (
            -u * (u - 1) * (u - 2) / 6 * series[i - 1]
            + (u + 1) * (u - 1) * (u - 2) / 2 * series[i]
            - (u + 1) * u * (u - 2) / 2 * series[i + 1]
            + (u + 1) * u * (u - 1) / 6 * series[i + 2]
        )

    return {key: [cubic(series, i * dt) for i in range(count)] for key, series in turned.items()}


def log_facts(directory: Path) -> dict[str, float]:
    """The grid points and steps SW4 reports."""
    text = (directory / "sw4.log").read_text()
    points = re.search(r"Total number of grid points \(without ghost points\):\s*(\S+)", text)
    steps = re.search(r"Number of time steps\s*=\s*(\d+)\s*dt:\s*(\S+)", text)
    return {
        "mpoints": float(points.group(1)) / 1e6,
        "steps": int(steps.group(1)),
        "dt": float(steps.group(2)),
    }


def reduce(raw: Path, data: Path, names: list[str]) -> None:
    data.mkdir(parents=True, exist_ok=True)
    parts = ("r", "t", "v")
    dt, exact = reference(SPREAD)
    count = len(exact["r"])
    wavelets = Wavelets(count, dt)
    exact_w = {key: wavelets.transform(series) for key, series in exact.items()}

    traces, rows, values = {}, [], {}
    for name in names:
        directory = raw / name
        facts = json.loads((directory / "facts.json").read_text())
        traces[name] = station(directory, dt, count)
        row = {
            "run": name,
            "label": VARIANTS[name]["label"],
            "h": VARIANTS[name]["spacing"] / (2 if VARIANTS[name].get("refine") else 1),
            **log_facts(directory),
            "gib": facts["resident_bytes"] / 2**30,
            "seconds": facts["seconds"],
        }
        for key in parts:
            em, pm = envelope_and_phase(wavelets.transform(traces[name][key]), exact_w[key])
            row[f"l2_{key}"] = 100 * l2(traces[name][key], exact[key])
            row[f"em_{key}"] = 100 * em
            row[f"pm_{key}"] = 100 * pm
        for measure in ("l2", "em", "pm"):
            row[f"{measure}_mean"] = sum(row[f"{measure}_{key}"] for key in parts) / 3
        # The amplitude relative to the reference: the trace's projection onto it.
        for key in parts:
            row[f"scale_{key}"] = 100 * (
                sum(a * b for a, b in zip(traces[name][key], exact[key]))
                / sum(b * b for b in exact[key])
                - 1
            )
        rows.append(row)
        for column, value in row.items():
            if column not in ("run", "label"):
                values[f"{name}_{column}"] = value
        print(name, {k: round(v, 2) for k, v in row.items() if k[:3] in ("l2_", "em_", "pm_")}, flush=True)

    header = list(rows[0])
    reportlib.write_csv(data / "runs.csv", header, ([row[c] for c in header] for row in rows))

    if "wide100" in traces and "s100" in traces:
        for key in parts:
            values[f"s100_from_wide_{key}"] = 100 * l2(traces["s100"][key], traces["wide100"][key])

    keep = range(0, count, 2)
    header = ["t"] + [f"exact_{key}" for key in parts]
    columns = [[i * dt for i in range(count)]] + [exact[key] for key in parts]
    for name in names:
        for key in parts:
            header.append(f"{name}_{key}")
            columns.append(traces[name][key])
    reportlib.write_csv(data / "traces.csv", header, ([c[i] for c in columns] for i in keep))
    values.update({"spread": SPREAD, "window": WINDOW, "layer": LAYER, "duration": DURATION})
    reportlib.write_values(data, values)


if __name__ == "__main__":
    if sys.argv[1] == "run":
        run(Path(sys.argv[2]), sys.argv[3])
    elif sys.argv[1] == "reduce":
        reduce(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4:])
    else:
        sys.exit(__doc__)
