#!/usr/bin/env python3
"""LOH.3 against a second reference, computed with Axitra, a discrete-wavenumber code for
point sources in flat layers (Cotton & Coutant 1997; examples/loh1/axitra.sh builds it),
which takes a quality factor that does not change with frequency, as the test defines it.

    python3 report/experiments/attenuation/loh3-axitra.py <data directory of attenuation> <data>

It reads the committed traces of attenuation/loh3 and attenuation/loh3-fine at the station
10 km from the epicentre (traces.csv: the organisers' reference and every run, on the
reference's samples), has examples/loh3/compare.py run Axitra for the same station, source
and samples, and measures the organisers' reference and every run against Axitra's trace:
the L2 misfit and the envelope and phase misfits of Kristeková et al. (2006), as
report/experiments/benchmarks/loh1.py computes them, and the factor on Axitra's trace that
fits each best. Axitra gives the speeds a constant-Q medium has at 1 Hz, the test at 2.5 Hz;
compare.py takes them from one to the other.

misfits.csv has a line per run, values.json every measure as <run>_<measure>_<part> with
the organisers' reference as the run `file`, and traces.csv Axitra's traces with the
organisers' and the 50 m grid's.
"""

import csv
import json
import math
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "benchmarks"))
sys.path.insert(0, str(ROOT / "examples/loh3"))
import compare  # noqa: E402
import loh1  # noqa: E402
import reportlib  # noqa: E402

PARTS = ("r", "t", "v")
# The runs on grids alone, coarsest first, with three mechanisms: what an order is fitted to.
GRIDS = ("h100", "h67", "h50", "h33", "h25")
# The run of examples/loh3.toml as it stands, whose traces the figure draws.
EXAMPLE = "h50"
# What a run's line keeps of its grid, from its experiment's grids.csv.
GRID = ("label", "h", "mechanisms", "ppw", "mcells")
# The first letters of the columns that hold a measure.
MEASURED = ("l2_", "em_", "pm_", "sca")


def columns(path: Path) -> dict[str, list[float]]:
    with path.open() as file:
        rows = list(csv.DictReader(file))
    return {name: [float(row[name]) for row in rows] for name in rows[0]}


def scale(trace: list[float], reference: list[float]) -> float:
    """The factor on `reference` that fits `trace` best in the least-squares sense."""
    return sum(a * b for a, b in zip(trace, reference)) / sum(b * b for b in reference)


def main(source: Path, data: Path) -> None:
    if not compare.AXITRA.exists():
        sys.exit(f"{compare.AXITRA} is missing: run examples/loh1/axitra.sh")
    data.mkdir(parents=True, exist_ok=True)
    coarse = columns(source / "loh3/traces.csv")
    fine = columns(source / "loh3-fine/traces.csv")
    times = coarse["t"]
    assert fine["t"] == times, "the two experiments' samples differ"
    count, dt = len(times), times[1] - times[0]
    spread = json.loads((source / "loh3/values.json").read_text())["spread"]
    second = compare.axitra(dt, count, spread)
    wavelets = loh1.Wavelets(count, dt)
    transforms = {key: wavelets.transform(second[key]) for key in PARTS}

    # The organisers' reference first, which only the values keep, then every run with what
    # its experiment says of its grid.
    series = {"file": {key: coarse[f"exact_{key}"] for key in PARTS}}
    grid, spacing = {"file": {}}, {}
    for table, facts in ((coarse, "loh3/grids.csv"), (fine, "loh3-fine/grids.csv")):
        with (source / facts).open() as file:
            for row in csv.DictReader(file):
                series[row["run"]] = {key: table[f"{row['run']}_{key}"] for key in PARTS}
                grid[row["run"]] = {column: row[column] for column in GRID}
                spacing[row["run"]] = float(row["h"])

    rows, values = [], {}
    for name, trace in series.items():
        row = {"run": name, **grid[name]}
        for key in PARTS:
            em, pm = loh1.envelope_and_phase(wavelets.transform(trace[key]), transforms[key])
            row[f"l2_{key}"] = 100 * loh1.l2(trace[key], second[key])
            row[f"em_{key}"] = 100 * em
            row[f"pm_{key}"] = 100 * pm
            row[f"scale_{key}"] = scale(trace[key], second[key])
        for measure in ("l2", "em", "pm"):
            row[f"{measure}_mean"] = sum(row[f"{measure}_{key}"] for key in PARTS) / 3
        if name != "file":
            rows.append(row)
        for column, value in row.items():
            if column != "run" and column not in GRID:
                values[f"{name}_{column}"] = value
        print(name, {k: round(v, 2) for k, v in row.items() if k[:3] in MEASURED}, flush=True)
    header = list(rows[0])
    reportlib.write_csv(data / "misfits.csv", header, ([row[c] for c in header] for row in rows))

    # The order the L2 misfit falls at with the spacing, a least-squares slope in logarithms
    # over the grids that are there, and each finer grid's misfit over the next coarser one's.
    grids = [name for name in GRIDS if name in series]
    for key in (*PARTS, "mean"):
        x = [math.log(spacing[name]) for name in grids]
        y = [math.log(values[f"{name}_l2_{key}"]) for name in grids]
        mx, my = sum(x) / len(x), sum(y) / len(y)
        values[f"order_l2_{key}"] = sum((a - mx) * (b - my) for a, b in zip(x, y)) / sum(
            (a - mx) ** 2 for a in x
        )
    values["grids"] = len(grids)

    # Axitra's traces with the organisers' and the example's grid's beside them, to draw.
    header = ["t"] + [f"axitra_{key}" for key in PARTS]
    table = [times] + [second[key] for key in PARTS]
    for name in ("file", EXAMPLE):
        header += [f"{name}_{key}" for key in PARTS]
        table += [series[name][key] for key in PARTS]
    reportlib.write_csv(data / "traces.csv", header, ([c[i] for c in table] for i in range(count)))
    for key in PARTS:
        values[f"peak_{key}"] = max(abs(x) for x in second[key])
    values.update(
        {
            "axitra_frequency": compare.AXITRA_FREQUENCY,
            "reference_frequency": compare.REFERENCE_FREQUENCY,
            "samples": compare.SAMPLES,
            "highest_frequency": compare.HIGHEST,
            "period_km": compare.PERIOD / 1e3,
        }
    )
    reportlib.write_values(data, values)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(Path(sys.argv[1]), Path(sys.argv[2]))
