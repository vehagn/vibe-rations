"""Transmission against reflection on the disk (studies/hessian_study/transmission.rs): a well
survey's five cases run side by side, then reduced to what the report's Hessian and error-bar
sections read.

    python3 report/experiments/hessian/transmission.py run {raw} <survey> <threads>
    python3 report/experiments/hessian/transmission.py reduce {raw} {data} <survey>

`<survey>` is `vsp` (sources on the top line, receivers down the left well) or `crosswell`
(sources down the left well, receivers down the right). Its cases: L-BFGS for 200 iterations
at 20% and 2% (`_20_lbfgs`, `_2_lbfgs`), the Hessian's blocks and columns at four points
(`_psf`), and the linearised posterior at the start and at L-BFGS's model at 20% (`_start`,
`_final`). The surface and every-side surveys are the report's `hessian/disk-*` and
`hessian/posterior-*`, which the study repeats bit for bit. `run` starts the five at once,
each on `<threads>` threads (0: every core), and fails if any does. Without cargo it runs the
study built beforehand beside the solver (`cargo test --release --test hessian_study
--no-run`).

Written by `reduce`:
- `<case>.csv` for each inversion: the iteration, the misfit relative to the start's, and the
  scores over the target (the disk and 100 m about it) and over every free node, as disk.py's
  but by iteration rather than work;
- `model-<case>-<p>.png`: the last model, r = m/m0 - 1 of p in the free square, divided by the
  contrast, in viridis from -1 to 1;
- `blocks.csv`: the 3 x 3 blocks at each point, as disk.py writes them;
- `column-<survey>-<model>-<kind>-<bump>-<p>.png`: the Hessian's column for a bump at the
  centre, its part in p, divided by the largest magnitude of the bump's own part, in viridis
  from -1 to 1;
- posterior.py's files for `<survey>_start` and `<survey>_final`;
- `values.json`: posterior.py's values, and the inversions' and blocks' under `20_`, `2_`.
"""

from __future__ import annotations

import json
import math
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
sys.path.insert(0, str(HERE))
import reportlib  # noqa: E402
import posterior  # noqa: E402

PARAMETERS = ["vp", "vs", "rho"]
START = {"vp": 3000.0, "vs": 1732.0, "rho": 2500.0}
CONTRASTS = {"20": 0.2, "2": 0.02}
SCORES = ["vp_error", "vs_error", "rho_crosstalk", "vp_cosine", "vs_cosine"]
# Iterations the text quotes besides the last.
QUOTED = [50, 100]
# The free square around the disk: nodes 40 to 120 of the 161 along x and z.
LO, HI = 40, 121


def cases(survey: str) -> list[str]:
    return [f"{survey}_{k}" for k in ("20_lbfgs", "2_lbfgs", "psf", "start", "final")]


def test_command() -> list[str]:
    """`cargo test` where there is cargo; else the study built beside the solver first on PATH
    (`--no-build`), in its `deps/` or beside it."""
    if shutil.which("cargo"):
        return ["cargo", "test", "--release", "--test", "hessian_study", "--"]
    solver = shutil.which("vibe-rations")
    home = Path(solver).resolve().parent if solver else Path("target/release")
    built = sorted((p for d in (home, home / "deps") for p in d.glob("hessian_study*")
                    if p.is_file() and not p.suffix), key=lambda p: p.stat().st_mtime)
    if not built:
        sys.exit(f"no cargo, and no hessian_study test built in {home} or its deps/")
    return [str(built[-1])]


def run(raw: Path, survey: str, threads: int) -> None:
    env = dict(os.environ, VIBE_RATIONS_REPORT_RAW=str(raw))
    if threads > 0:
        env["RAYON_NUM_THREADS"] = str(threads)
    test = test_command()
    flags = ["--ignored", "--exact", "--nocapture", "--test-threads", "1"]
    (raw / "logs").mkdir(parents=True, exist_ok=True)
    running = []
    for case in cases(survey):
        log = open(raw / "logs" / f"{case}.log", "w")
        running.append((case, subprocess.Popen(test + flags + [f"transmission::{case}"],
                                                env=env, stdout=log, stderr=subprocess.STDOUT)))
    failed = [case for case, p in running if p.wait() != 0]
    if failed:
        sys.exit(f"failed: {', '.join(failed)}")


def crop(values, nx: int) -> list[list[float]]:
    return [[values[k * nx + i] for i in range(LO, HI)] for k in range(LO, HI)]


def inversion(raw: Path, data: Path, case: str, key: str, contrast: float,
              values: dict) -> None:
    lines = [json.loads(l) for l in (raw / case / "history.jsonl").read_text().splitlines()]
    first = lines[0]["misfit"]
    rows = [[l["iteration"], l["misfit"] / first] + [l["target"][s] for s in SCORES]
            + [l["free"][s] for s in SCORES] for l in lines]
    reportlib.write_csv(data / f"{case}.csv",
                        ["iteration", "misfit"] + [f"target_{s}" for s in SCORES]
                        + [f"free_{s}" for s in SCORES], rows)
    last = lines[-1]
    values[f"{key}_iterations"] = last["iteration"]
    values[f"{key}_misfit"] = last["misfit"] / first
    for s in SCORES:
        values[f"{key}_{s}"] = last["target"][s]
        values[f"{key}_free_{s}"] = last["free"][s]
    for i in QUOTED:
        at = next((l for l in lines if l["iteration"] == i), None)
        if at is not None:
            for s in SCORES[:3]:
                values[f"{key}_{s}_at_{i}"] = at["target"][s]
    model = raw / case / f"model-{last['iteration']}"
    for p in PARAMETERS:
        shape, v = reportlib.load_npy(model / f"{p}.npy")
        rel = [(x / START[p] - 1.0) / contrast for x in v]
        reportlib.write_png(data / f"model-{case}-{p}.png", crop(rel, shape[-1]), -1.0, 1.0,
                            "viridis", scale=2)


def blocks(raw: Path, data: Path, survey: str, values: dict) -> None:
    case = f"{survey}_psf"
    out = json.loads((raw / case / "blocks.json").read_text())
    rows = []
    for key, b in out["blocks"].items():
        model, kind, point = key.split("-")
        corr = lambda i, j: b[i][j] / math.sqrt(abs(b[i][i] * b[j][j]))
        rows.append(["20", model, kind, point, b[0][0], b[1][1], b[2][2],
                     corr(0, 1), corr(0, 2), corr(1, 2)])
        if point == "centre":
            for (i, j), pair in zip(((0, 1), (0, 2), (1, 2)), ("vp_vs", "vp_rho", "vs_rho")):
                values[f"20_{model}_{kind}_{pair}"] = corr(i, j)
            for i, p in enumerate(PARAMETERS):
                values[f"20_{model}_{kind}_{p}_diagonal"] = b[i][i]
            values[f"20_{model}_{kind}_rho_over_vs"] = b[2][2] / b[1][1]
    reportlib.write_csv(data / "blocks.csv",
                        ["contrast", "model", "kind", "point", "vp", "vs", "rho",
                         "vp_vs", "vp_rho", "vs_rho"], rows)
    # The coupling of vs and rho, and the full Hessian's diagonals, over the four points.
    for model, kind in (("start", "gn"), ("truth", "gn"), ("start", "full")):
        own = [r for r in rows if r[1] == model and r[2] == kind]
        couplings = [r[9] for r in own]
        values[f"20_{model}_{kind}_vs_rho_min"] = min(couplings)
        values[f"20_{model}_{kind}_vs_rho_max"] = max(couplings)
        for i, p in enumerate(PARAMETERS):
            values[f"20_{model}_{kind}_{p}_diagonal_min"] = min(r[4 + i] for r in own)
            values[f"20_{model}_{kind}_{p}_diagonal_max"] = max(r[4 + i] for r in own)
    # The columns at the centre, put back on the grid.
    nx = out["grid"][0]
    for name in ("start-gn", "start-full", "truth-gn"):
        for bump in PARAMETERS:
            _, column = reportlib.load_npy(raw / case / f"{name}-centre-{bump}.npy")
            fields = {p: [0.0] * (nx * nx) for p in PARAMETERS}
            for (p, i, k), v in zip(out["unknowns"], column):
                fields[p][k * nx + i] = v
            peak = max(abs(v) for v in fields[bump]) or 1.0
            for p in PARAMETERS:
                reportlib.write_png(data / f"column-{survey}-{name}-{bump}-{p}.png",
                                    crop([v / peak for v in fields[p]], nx), -1.0, 1.0,
                                    "viridis", scale=2)


def reduce(raw: Path, data: Path, survey: str) -> None:
    data.mkdir(parents=True, exist_ok=True)
    posterior.reduce(raw, data, [f"{survey}_start", f"{survey}_final"])
    values = json.loads((data / "values.json").read_text())
    for c, contrast in CONTRASTS.items():
        inversion(raw, data, f"{survey}_{c}_lbfgs", f"{c}_lbfgs", contrast, values)
    blocks(raw, data, survey, values)
    reportlib.write_values(data, values)


if __name__ == "__main__":
    command, raw = sys.argv[1], Path(sys.argv[2])
    if command == "run":
        run(raw, sys.argv[3], int(sys.argv[4]))
    elif command == "reduce":
        reduce(raw, Path(sys.argv[3]), sys.argv[4])
    else:
        sys.exit(f"unknown command {command}")
