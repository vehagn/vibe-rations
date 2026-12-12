#!/usr/bin/env python3
"""What attenuation costs a run on the CPU and on a GPU: LOH.1 and LOH.3, the same grid
without attenuation and with it, and a small attenuating run, each stepped by the CPU,
through CUDA and through OpenCL.

    python3 report/experiments/attenuation/cards.py configs <raw>
    python3 report/experiments/attenuation/cards.py run <raw> <run> <configuration> <route>
    python3 report/experiments/attenuation/cards.py speeds <raw> <data>

`configs` writes examples/explosion.toml with quality factors into <raw>, the small run.
`run` makes one run into <raw>/<run>-<route>, the route being `cpu`, `cuda` or `opencl`,
and keeps beside it how long the command took and the speed the solver itself reports
when its last step is done: interior nodes times steps over the time spent stepping, in
millions a second, without the set-up. `speeds` writes a line per run and route into
speeds.csv, with the memory the plan counts for it, and adds the ratios the report quotes
to values.json, which report/experiments/verification/gpu.py's `compare` has written by
then: that script compares every file of <run>-cuda and <run>-opencl with <run>-cpu's
byte for byte, here as for verification/gpu.
"""

import json
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
ROUTES = ("cpu", "cuda", "opencl")
# The small run's quality factors, in a solid whose Qp may be at most 0.75 (vp/vs)² Qs.
QUALITY = "qp = 80.0\nqs = 40.0\n"
# The pair on one grid whose speeds give what attenuation costs.
ELASTIC, ATTENUATING = "loh1", "loh3"


def configs(raw: Path) -> None:
    raw.mkdir(parents=True, exist_ok=True)
    text = (ROOT / "examples/explosion.toml").read_text()
    text, found = re.subn(r"^(rho = .*\n)", r"\1" + QUALITY, text, flags=re.MULTILINE)
    assert found == 1, f"{found} layers in examples/explosion.toml"
    (raw / "explosion.toml").write_text(
        "# examples/explosion.toml with quality factors, as"
        " report/experiments/attenuation/cards.py wrote it\n\n" + text[text.index("[grid]") :]
    )


def run(raw: Path, name: str, config: str, route: str) -> None:
    assert route in ROUTES, route
    out = raw / f"{name}-{route}"
    command = ["vibe-rations", "run", config, "--out", str(out)]
    if route != "cpu":
        command.append(f"--gpu={route}")
    print(" ".join(command), flush=True)
    start = time.monotonic()
    done = subprocess.run(command, cwd=ROOT, stderr=subprocess.PIPE, text=True)
    seconds = time.monotonic() - start
    sys.stderr.write(done.stderr)
    if done.returncode:
        sys.exit(done.returncode)
    reports = re.findall(r"^step\s+(\d+)/(\d+) .*?(\d+) Mcells/s", done.stderr, flags=re.MULTILINE)
    if not reports or reports[-1][0] != reports[-1][1]:
        sys.exit(f"{name}-{route}: the run did not report its last step's speed")
    facts = {"config": config, "seconds": round(seconds, 1), "mcells_per_second": int(reports[-1][2])}
    (raw / f"{name}-{route}.json").write_text(json.dumps(facts) + "\n")


def speeds(raw: Path, data: Path) -> None:
    rows, values = [], json.loads((data / "values.json").read_text())
    names = sorted(p.name.removesuffix("-cpu") for p in raw.glob("*-cpu"))
    for name in names:
        summary = json.loads((raw / f"{name}-cpu" / "run.json").read_text())
        nodes = summary["points"][0] * summary["points"][1] * summary["points"][2]
        mechanisms = (summary.get("attenuation") or {}).get("mechanisms", 0)
        for route in ROUTES:
            facts = json.loads((raw / f"{name}-{route}.json").read_text())
            plan = json.loads(
                subprocess.run(
                    ["vibe-rations", "plan", facts["config"], "--json"],
                    cwd=ROOT,
                    check=True,
                    stdout=subprocess.PIPE,
                    text=True,
                ).stdout
            )
            held = plan["memory"]["run"]["peak"] if route == "cpu" else plan["memory"]["gpu_device"]
            rows.append(
                [
                    name,
                    route,
                    mechanisms,
                    nodes / 1e6,
                    summary["steps"],
                    facts["mcells_per_second"],
                    facts["seconds"],
                    held / 2**30,
                ]
            )
            values[f"{name}_{route}_speed"] = facts["mcells_per_second"]
            values[f"{name}_{route}_seconds"] = facts["seconds"]
            values[f"{name}_{route}_gib"] = held / 2**30
        values[f"{name}_mechanisms"] = mechanisms
    reportlib.write_csv(
        data / "speeds.csv",
        ["run", "route", "mechanisms", "mnodes", "steps", "mcells_per_second", "seconds", "gib"],
        rows,
    )
    # What a node's update costs with attenuation, as a multiple of the elastic one's time,
    # and the memory as a multiple, by route.
    for route in ROUTES:
        values[f"{route}_times"] = (
            values[f"{ELASTIC}_{route}_speed"] / values[f"{ATTENUATING}_{route}_speed"]
        )
        values[f"{route}_memory_times"] = (
            values[f"{ATTENUATING}_{route}_gib"] / values[f"{ELASTIC}_{route}_gib"]
        )
        values[f"{route}_over_cpu"] = (
            values[f"{ATTENUATING}_{route}_speed"] / values[f"{ATTENUATING}_cpu_speed"]
        )
    reportlib.write_values(data, values)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "configs":
        configs(Path(sys.argv[2]))
    elif len(sys.argv) == 6 and sys.argv[1] == "run":
        run(Path(sys.argv[2]), *sys.argv[3:6])
    elif len(sys.argv) == 4 and sys.argv[1] == "speeds":
        speeds(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
