#!/usr/bin/env python3
"""LOH.3 (examples/loh3.toml), LOH.1 with attenuation, against the frequency–wavenumber
solution its organisers distributed, on several grids and with five mechanisms for three.

    python3 report/experiments/attenuation/loh3.py run <raw> <variant>
    python3 report/experiments/attenuation/loh3.py reduce <raw> <data> <variant>...

`run` writes the variant's configuration into <raw> from the example, runs it there with
`vibe-rations run` and notes how long that took. `reduce` compares the velocity at the
station 10 km from the epicentre with the reference (examples/loh3/fetch.sh fetches it),
convolved with the run's moment rate, as LOH.1's experiment does and with its measures
(report/experiments/benchmarks/loh1.py: the L2 misfit and the envelope and phase misfits of
Kristeková et al. 2006), and writes the table, curves and values the report shows. The
curves keep every sample of the reference, which attenuation/loh3-axitra measures against
a second reference.
"""

import json
import math
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "benchmarks"))
import loh1  # noqa: E402
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
EXAMPLE = ROOT / "examples/loh3.toml"
REFERENCE = ROOT / "data/loh3/LOH.3_prose_corrected"
PARTS = ("r", "t", "v")

# What each variant changes in the example: the spacing (m) and the number of mechanisms.
VARIANTS = {
    "h100": {"spacing": 100.0, "label": "100 m"},
    "h67": {"spacing": 200.0 / 3.0, "label": "66.7 m"},
    "h50": {"spacing": 50.0, "label": "50 m (the example)"},
    "m5": {"spacing": 50.0, "mechanisms": 5, "label": "50 m: five mechanisms"},
    "h33": {"spacing": 100.0 / 3.0, "label": "33.3 m"},
    "h25": {"spacing": 25.0, "label": "25 m"},
}


def configuration(name: str) -> str:
    """The example with the variant's changes, each of which must find its line."""
    variant = VARIANTS[name]
    h = variant["spacing"]
    text = EXAMPLE.read_text()
    text = text[text.index("[grid]") :]

    def swap(pattern: str, line: str) -> None:
        nonlocal text
        text, found = re.subn(pattern, line, text, flags=re.MULTILINE)
        assert found == 1, f"{pattern}: {found} lines in {EXAMPLE}"

    points = [round(extent / h) + 1 for extent in (12000, 14000, 5000)]
    swap(r"^points = .*$", f"points = {points}")
    swap(r"^spacing = .*$", f"spacing = {h!r}")
    swap(r"^mechanisms = .*$", f"mechanisms = {variant.get('mechanisms', 3)}")
    return f"# {name}: examples/loh3.toml as report/experiments/attenuation/loh3.py changed it\n\n{text}"


def run(raw: Path, name: str) -> None:
    raw.mkdir(parents=True, exist_ok=True)
    config = raw / f"{name}.toml"
    config.write_text(configuration(name))
    command = ["vibe-rations", "run", str(config), "--out", str(raw / name), "--quiet"]
    print(" ".join(command), flush=True)
    start = time.monotonic()
    subprocess.run(command, cwd=ROOT, check=True)
    (raw / name / "seconds.txt").write_text(f"{time.monotonic() - start:.1f}\n")


def spread_of(facts: dict) -> float:
    """The spread (s) of a run's Gaussian moment rate, from its dominant frequency."""
    return round(1 / (math.pi * facts["sources"][0]["dominant_frequency"] * math.sqrt(2)), 6)


def reduce(raw: Path, data: Path, names: list[str]) -> None:
    data.mkdir(parents=True, exist_ok=True)
    loh1.REFERENCE = REFERENCE
    facts = {name: json.loads((raw / name / "run.json").read_text()) for name in names}
    (spread,) = {spread_of(f) for f in facts.values()}
    dt, exact = loh1.reference(spread)
    count = len(exact["r"])
    wavelets = loh1.Wavelets(count, dt)
    transforms = {key: wavelets.transform(series) for key, series in exact.items()}

    traces, rows, values = {}, [], {}
    for name in names:
        f = facts[name]
        traces[name] = loh1.station(raw / name, dt, count)
        row = {
            "run": name,
            "label": VARIANTS[name]["label"],
            "h": f["spacing"][0],
            "mechanisms": f["attenuation"]["mechanisms"],
            "ppw": f["points_per_wavelength"],
            "mcells": math.prod(f["points"]) / 1e6,
            "steps": f["steps"],
            "gib": f["memory_bytes"] / 2**30,
            "seconds": float((raw / name / "seconds.txt").read_text()),
        }
        for key in PARTS:
            em, pm = loh1.envelope_and_phase(wavelets.transform(traces[name][key]), transforms[key])
            row[f"l2_{key}"] = 100 * loh1.l2(traces[name][key], exact[key])
            row[f"em_{key}"] = 100 * em
            row[f"pm_{key}"] = 100 * pm
        for measure in ("l2", "em", "pm"):
            row[f"{measure}_mean"] = sum(row[f"{measure}_{key}"] for key in PARTS) / 3
        rows.append(row)
        for column, value in row.items():
            if column not in ("run", "label"):
                values[f"{name}_{column}"] = value
        print(name, {k: round(v, 2) for k, v in row.items() if k[:3] in ("l2_", "em_", "pm_")}, flush=True)

    header = list(rows[0])
    reportlib.write_csv(data / "grids.csv", header, ([row[c] for c in header] for row in rows))

    header = ["t"] + [f"exact_{key}" for key in PARTS]
    columns = [[i * dt for i in range(count)]] + [exact[key] for key in PARTS]
    for name in names:
        for key in PARTS:
            header.append(f"{name}_{key}")
            columns.append(traces[name][key])
    reportlib.write_csv(data / "traces.csv", header, ([c[i] for c in columns] for i in range(count)))

    # What the runs say of their medium: the same for every grid, so the first one's.
    loss = facts[names[0]]["attenuation"]
    values.update(
        {
            "spread": spread,
            "window": loh1.WINDOW,
            "reference_interval_ms": dt * 1e3,
            "band_low": loss["band"][0],
            "band_high": loss["band"][1],
            "reference_frequency": loss["reference_frequency"],
            "q_error_percent": 100 * loss["q_error"],
            "duration": facts[names[0]]["duration"],
        }
    )
    for key in PARTS:
        values[f"peak_{key}"] = max(abs(x) for x in exact[key])
    reportlib.write_values(data, values)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "run":
        run(Path(sys.argv[2]), sys.argv[3])
    elif len(sys.argv) > 4 and sys.argv[1] == "reduce":
        reduce(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4:])
    else:
        sys.exit(__doc__)
