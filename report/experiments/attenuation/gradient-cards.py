#!/usr/bin/env python3
"""What a gradient costs in a medium that attenuates, on the CPU and on a GPU: the
tutorial's gradient as it is and with quality factors, each made by the CPU, through CUDA
and through OpenCL.

    python3 report/experiments/attenuation/gradient-cards.py configs <raw>
    python3 report/experiments/attenuation/gradient-cards.py costs <raw> <data>

`configs` writes the tutorial's two configurations (report/experiments/usage/inversion/)
into <raw> twice: as `elastic-truth.toml` and `elastic-start.toml`, and with a Qp and a Qs
in every layer and sphere as `attenuating-truth.toml` and `attenuating-start.toml`. The
observed traces of each pair come from its own truth, so the attenuating gradient is of
data that attenuate too.

`costs` reads what each gradient's `gradient.json` records: the time the whole gradient
took, a GPU's opening included, and for the CPU the memory the run held at its peak. A
GPU's memory is what the plan counts on the device. It checks that each run was made by
the route its directory names, writes a line per run and route into costs.csv, and adds
the ratios the report quotes to values.json, which
report/experiments/verification/gpu.py's `compare` has written by then: that script
compares every file of <run>-cuda and <run>-opencl with <run>-cpu's byte for byte, here
as for verification/gpu.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
TUTORIAL = Path(__file__).resolve().parents[1] / "usage" / "inversion"
ROUTES = ("cpu", "cuda", "opencl")
RUNS = ("elastic", "attenuating")
# The quality factors, in a solid whose Qp may be at most 0.75 (vp/vs)² Qs.
QUALITY = "qp = 80.0\nqs = 40.0\n"


def configs(raw: Path) -> None:
    raw.mkdir(parents=True, exist_ok=True)
    for name, bodies in (("truth", 2), ("start", 1)):
        text = (TUTORIAL / f"{name}.toml").read_text()
        (raw / f"elastic-{name}.toml").write_text(text)
        lossy, found = re.subn(r"^(rho = .*\n)", r"\1" + QUALITY, text, flags=re.MULTILINE)
        if found != bodies or "qp" in text:
            sys.exit(f"the tutorial's {name}.toml has changed: {found} layers and spheres")
        (raw / f"attenuating-{name}.toml").write_text(lossy)


def made_by(device, route: str) -> bool:
    """Whether a gradient whose summary names `device` was made by `route`: NVIDIA's OpenCL
    calls its version "OpenCL 3.0 CUDA", so "CUDA" alone tells nothing."""
    if route == "cpu":
        return not device
    if not isinstance(device, str) or "the CPU's arithmetic" not in device:
        return False
    return "OpenCL" in device if route == "opencl" else "(CUDA," in device


def costs(raw: Path, data: Path) -> None:
    rows, values = [], json.loads((data / "values.json").read_text())
    for run in RUNS:
        config = raw / f"{run}-start.toml"
        plan = json.loads(
            subprocess.run(
                ["vibe-rations", "plan", str(config), "--json"],
                cwd=ROOT,
                check=True,
                stdout=subprocess.PIPE,
                text=True,
            ).stdout
        )
        mechanisms = None
        for route in ROUTES:
            summary = json.loads((raw / f"{run}-{route}" / "gradient.json").read_text())
            if not made_by(summary.get("device"), route):
                sys.exit(f"{run}-{route}: made on {summary.get('device')}, not by {route}")
            if "checkpoints" not in summary["strategy"]:
                sys.exit(f"{run}-{route}: the forward field was not replayed from checkpoints")
            if route == "cpu":
                held = summary["memory_bytes"]
                forward = json.loads((raw / f"{run}-cpu" / "run.json").read_text())
                mechanisms = (forward.get("attenuation") or {}).get("mechanisms", 0)
                values[f"{run}_mechanisms"] = mechanisms
                values[f"{run}_checkpoint_every"] = summary["checkpoint_every"]
            else:
                held = plan["memory"]["gradient"]["gpu_device"]
            rows.append(
                [
                    run,
                    route,
                    mechanisms,
                    summary["checkpoint_every"],
                    summary["wall_seconds"],
                    held / 2**30,
                ]
            )
            values[f"{run}_{route}_seconds"] = summary["wall_seconds"]
            values[f"{run}_{route}_gib"] = held / 2**30
    reportlib.write_csv(
        data / "costs.csv",
        ["run", "route", "mechanisms", "checkpoint_every", "seconds", "gib"],
        rows,
    )
    # What a gradient costs with attenuation, as a multiple of the elastic one's time and
    # memory, by route; and how much faster than the CPU each route makes it.
    elastic, attenuating = RUNS
    for route in ROUTES:
        values[f"{route}_times"] = (
            values[f"{attenuating}_{route}_seconds"] / values[f"{elastic}_{route}_seconds"]
        )
        values[f"{route}_memory_times"] = (
            values[f"{attenuating}_{route}_gib"] / values[f"{elastic}_{route}_gib"]
        )
        values[f"{route}_over_cpu"] = (
            values[f"{attenuating}_cpu_seconds"] / values[f"{attenuating}_{route}_seconds"]
        )
    reportlib.write_values(data, values)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "configs":
        configs(Path(sys.argv[2]))
    elif len(sys.argv) == 4 and sys.argv[1] == "costs":
        costs(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
