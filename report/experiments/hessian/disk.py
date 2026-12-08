"""The disk study (studies/hessian_disk.rs): its cases run side by side, then reduced to what the
report's Hessian section reads.

    python3 report/experiments/hessian/disk.py run {raw} <survey> <threads>
    python3 report/experiments/hessian/disk.py reduce {raw} {data} <survey>

`<survey>` is `edges` or `top`: its eight cases (2% and 20%; L-BFGS, truncated Gauss-Newton,
truncated full Newton, Hessian columns), the two Newton kinds again with smaller, adaptive inner
budgets (`gn5`, `newton5`: at 20% from the edges, at both contrasts from the top), and `disk_costs`, which times each kind of run so that
the cases' work is counted on one scale, in gradient runs per shot. `run` starts the cases at
once, each on `<threads>` threads, and fails if any does. Without cargo it runs the test built
beforehand beside the solver (`cargo test --release --test hessian_disk --no-run`).

Written by `reduce`:
- `<case>.csv` for each inversion: work, misfit relative to the start's, and the scores over the
  target (the disk and 100 m about it) and over every free node;
- `equal-work.csv`: each case's scores at the smallest final work among a survey and contrast's
  three methods, interpolated in the work between iterations;
- `adaptive.csv`: each adaptive case's last scores, and the fixed budget's and L-BFGS's at the
  same work (their last, if they stop short of it);
- `blocks.csv`: the 3 x 3 Hessian blocks between the parameters' bumps at each point, as
  diagonals and correlations;
- `model-<case>-<p>.png`: each inversion's last model, r = m/m0 - 1 of p in the free square,
  divided by the disk's contrast; `column-<case>-<model>-<kind>-<bump>-<p>.png`: the Hessian's
  column for a bump of one parameter at the centre, its part in p, divided by the largest
  magnitude of the bump parameter's own part;
- `values.json`.
"""

from __future__ import annotations

import json
import math
import os
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

CONTRASTS = {"2": 0.02, "20": 0.2}
METHODS = ["lbfgs", "gn", "newton"]
PARAMETERS = ["vp", "vs", "rho"]
# The contrasts each survey's Newton steps also run with smaller, adaptive inner budgets.
ADAPTIVE = {"edges": ["20"], "top": ["2", "20"]}
# The free square around the disk: nodes 40 to 120 of the 161 along x and z.
LO, HI = 40, 121


def cases(survey: str) -> list[str]:
    fixed = [f"{survey}_{c}_{m}" for c in CONTRASTS for m in METHODS + ["psf"]]
    return fixed + [f"{survey}_{c}_{m}5" for c in ADAPTIVE[survey] for m in ("gn", "newton")]


def test_command() -> list[str]:
    """`cargo test` where there is cargo; else the test's binary built beside the solver first
    on PATH, for a host that runs what was built elsewhere (`--no-build`): in its `deps/` from
    `cargo test --no-run`, or beside it from `just mac-test hessian_disk`."""
    if shutil.which("cargo"):
        return ["cargo", "test", "--release", "--test", "hessian_disk", "--"]
    solver = shutil.which("vibe-rations")
    home = Path(solver).resolve().parent if solver else Path("target/release")
    built = sorted((p for d in (home, home / "deps") for p in d.glob("hessian_disk*")
                    if p.is_file() and not p.suffix), key=lambda p: p.stat().st_mtime)
    if not built:
        sys.exit(f"no cargo, and no hessian_disk test built in {home} or its deps/")
    return [str(built[-1])]


def run(raw: Path, survey: str, threads: int) -> None:
    env = dict(os.environ, VIBE_RATIONS_REPORT_RAW=str(raw), RAYON_NUM_THREADS=str(threads))
    test = test_command()
    flags = ["--ignored", "--exact", "--nocapture", "--test-threads", "1"]
    (raw / "logs").mkdir(parents=True, exist_ok=True)
    subprocess.run(test + flags + ["disk_costs"], env=env, check=True,
                   stdout=open(raw / "logs" / "disk_costs.log", "w"), stderr=subprocess.STDOUT)
    running = []
    for case in cases(survey):
        log = open(raw / "logs" / f"{case}.log", "w")
        running.append((case, subprocess.Popen(test + flags + [case], env=env, stdout=log,
                                                stderr=subprocess.STDOUT)))
    failed = [case for case, p in running if p.wait() != 0]
    if failed:
        sys.exit(f"failed: {', '.join(failed)}")


def history(raw: Path, case: str) -> list[dict]:
    lines = [json.loads(l) for l in (raw / case / "history.jsonl").read_text().splitlines()]
    return [l for l in lines if "iteration" in l and "work" in l]


def work(line: dict, start: dict, costs: dict) -> float:
    """The work since the start (the observed traces and the start's gradients, the same for
    every method), in gradient runs per shot: the start's line counts one forward run a shot."""
    w, w0 = line["work"], start["work"]
    seconds = sum((w[k] - w0[k]) * costs[k] for k in ("forward", "gradient", "gauss_newton", "full"))
    return seconds / (costs["gradient"] * w0["forward"])


SCORES = ["vp_error", "vs_error", "rho_crosstalk", "vp_cosine", "vs_cosine"]


def at_work(rows: list[list[float]], budget: float) -> list[float]:
    """The row interpolated linearly in its first column (work) at `budget`."""
    for a, b in zip(rows, rows[1:]):
        if a[0] <= budget <= b[0]:
            t = (budget - a[0]) / ((b[0] - a[0]) or 1.0)
            return [x + t * (y - x) for x, y in zip(a, b)]
    return rows[-1]


def crop(values, nx: int) -> list[list[float]]:
    return [[values[k * nx + i] for i in range(LO, HI)] for k in range(LO, HI)]


HEADER = ["work", "misfit"] + [f"target_{s}" for s in SCORES] + [f"free_{s}" for s in SCORES]


def track(raw: Path, data: Path, case: str, key: str, contrast: float, costs: dict,
          values: dict) -> list[list[float]]:
    """One inversion's rows, written as `<case>.csv`, its last values under `key` and its last
    model's pictures."""
    lines = history(raw, case)
    first = lines[0]["misfit"]
    rows = [
        [work(l, lines[0], costs), l["misfit"] / first]
        + [l["target"][s] for s in SCORES]
        + [l["free"][s] for s in SCORES]
        for l in lines
    ]
    reportlib.write_csv(data / f"{case}.csv", HEADER, rows)
    last = rows[-1]
    values[f"{key}_iterations"] = lines[-1]["iteration"]
    values[f"{key}_work"] = last[0]
    values[f"{key}_misfit_percent"] = 100 * last[1]
    for s, v in zip(SCORES, last[2:7]):
        values[f"{key}_{s}"] = v
    if not key.endswith("lbfgs"):
        inner = [l["extra"]["more"]["inner"] for l in lines[1:] if "more" in l["extra"]]
        values[f"{key}_negative_curvature"] = sum(i["negative_curvature"] for i in inner)
    # The last model, scaled by the contrast.
    model = raw / case / f"model-{lines[-1]['iteration']}"
    if not model.exists():
        kept = sorted((p for p in (raw / case).glob("model-*")),
                      key=lambda p: int(p.name.split("-")[1]))
        model = kept[-1]
    for p in PARAMETERS:
        shape, v = reportlib.load_npy(model / f"{p}.npy")
        nx = shape[-1]
        start = {"vp": 3000.0, "vs": 1732.0, "rho": 2500.0}[p]
        rel = [(x / start - 1.0) / contrast for x in v]
        reportlib.write_png(data / f"model-{case}-{p}.png", crop(rel, nx), -1.0, 1.0,
                            "diverging", scale=2)
    return rows


def reduce(raw: Path, data: Path, survey: str) -> None:
    costs = json.loads((raw / "costs" / "costs.json").read_text())
    values: dict[str, object] = {
        f"cost_{k}_gradients": costs[k] / costs["gradient"]
        for k in ("forward", "gauss_newton", "full")
    }
    table, tracks = [], {}
    for c, contrast in CONTRASTS.items():
        tracks[c] = {m: track(raw, data, f"{survey}_{c}_{m}", f"{c}_{m}", contrast, costs, values)
                     for m in METHODS}
        budget = min(rows[-1][0] for rows in tracks[c].values())
        values[f"{c}_budget"] = budget
        for m, rows in tracks[c].items():
            r = at_work(rows, budget)
            table.append([survey, c, m, budget, r[1]] + r[2:7])
            for s, v in zip(SCORES, r[2:7]):
                values[f"{c}_{m}_{s}_at_budget"] = v
    reportlib.write_csv(data / "equal-work.csv",
                        ["survey", "contrast", "method", "work", "misfit"] + SCORES, table)

    # The smaller, adaptive inner budgets against the fixed one and L-BFGS at the same work.
    table = []
    for c in ADAPTIVE[survey]:
        for m in ("gn", "newton"):
            rows = track(raw, data, f"{survey}_{c}_{m}5", f"{c}_{m}5", CONTRASTS[c], costs,
                         values)
            w = rows[-1][0]
            fixed, lbfgs = at_work(tracks[c][m], w), at_work(tracks[c]["lbfgs"], w)
            table.append([survey, c, m, w] + rows[-1][2:5] + fixed[2:5] + lbfgs[2:5]
                         + [int(w > tracks[c]["lbfgs"][-1][0])])
            for s, f, l in zip(SCORES[:3], fixed[2:5], lbfgs[2:5]):
                values[f"{c}_{m}5_fixed_{s}"] = f
                values[f"{c}_{m}5_lbfgs_{s}"] = l
    reportlib.write_csv(data / "adaptive.csv",
                        ["survey", "contrast", "method", "work"]
                        + [f"{k}_{s}" for k in ("adaptive", "fixed", "lbfgs") for s in SCORES[:3]]
                        + ["lbfgs_ended"], table)

    rows = []
    for c in CONTRASTS:
        case = f"{survey}_{c}_psf"
        blocks = json.loads((raw / case / "blocks.json").read_text())
        for key, b in blocks["blocks"].items():
            model, kind, point = key.split("-")
            corr = lambda i, j: b[i][j] / math.sqrt(abs(b[i][i] * b[j][j]))
            rows.append([c, model, kind, point, b[0][0], b[1][1], b[2][2],
                         corr(0, 1), corr(0, 2), corr(1, 2)])
            if point == "centre":
                values[f"{c}_{model}_{kind}_vs_rho"] = corr(1, 2)
                values[f"{c}_{model}_{kind}_vp_vs"] = corr(0, 1)
                values[f"{c}_{model}_{kind}_vp_rho"] = corr(0, 2)
                for i, p in enumerate(PARAMETERS):
                    values[f"{c}_{model}_{kind}_{p}_diagonal"] = b[i][i]
        # The columns at the centre, put back on the grid.
        nx = blocks["grid"][0]
        layout = blocks["unknowns"]
        for name in ("start-gn", "start-full", "truth-gn"):
            for bump in PARAMETERS:
                path = raw / case / f"{name}-centre-{bump}.npy"
                _, column = reportlib.load_npy(path)
                fields = {p: [0.0] * (nx * nx) for p in PARAMETERS}
                for (p, i, k), v in zip(layout, column):
                    fields[p][k * nx + i] = v
                peak = max(abs(v) for v in fields[bump]) or 1.0
                for p in PARAMETERS:
                    scaled = [v / peak for v in fields[p]]
                    reportlib.write_png(data / f"column-{case}-{name}-{bump}-{p}.png",
                                        crop(scaled, nx), -1.0, 1.0, "diverging", scale=2)
    reportlib.write_csv(data / "blocks.csv",
                        ["contrast", "model", "kind", "point", "vp", "vs", "rho",
                         "vp_vs", "vp_rho", "vs_rho"], rows)
    reportlib.write_values(data, values)


if __name__ == "__main__":
    command, raw = sys.argv[1], Path(sys.argv[2])
    if command == "run":
        run(raw, sys.argv[3], int(sys.argv[4]))
    elif command == "reduce":
        reduce(raw, Path(sys.argv[3]), sys.argv[4])
    else:
        sys.exit(f"unknown command {command}")
