"""Error bars and cross-talk from the Hessian, on the disk (studies/hessian_posterior.rs): a
survey's two cases run side by side, then reduced to what the report's Hessian section reads.

    python3 report/experiments/hessian/posterior.py run {raw} <threads> <case>...
    python3 report/experiments/hessian/posterior.py reduce {raw} {data} <case>...

The cases are `<survey>_start`, the posterior at the homogeneous start with the resolution of
the truth's anomaly, `<survey>_final`, at the model L-BFGS reaches after 200 iterations at
20%, with the inversion's actual error, and `<survey>_drawn`, the same for a truth drawn from
the prior, for the surveys `edges` and `top`. `run` starts the
cases at once, each on `<threads>` threads (0: every core), and fails if any does. Without cargo it
runs the test built beforehand beside the solver (`cargo test --release --test
hessian_posterior --no-run`, or `just mac-test hessian_posterior`).

Written by `reduce`, for each case, its values under `start_` or `final_`:
- `spectrum-<case>.csv`: the eigenvalues μ of the prior-preconditioned Gauss-Newton Hessian,
  largest first, with their eigenvectors' shares in vp, vs and rho;
- `nystrom-<case>.csv`: per block of products, the rank, the trace the approximation had left
  out before the block joined, and the time;
- `levels-<case>.csv`: per noise level, the degrees of freedom the data resolve (in all and
  per parameter), the posterior's standard deviation over the prior's averaged over the
  target, the same-node correlations averaged there, and for the start R a's scores;
- `curvature-<case>.csv`: Gauss-Newton and full Hessian curvature along some eigenvectors;
- `threshold-<eta>.csv`: the eigenvalue 1/(sigma^2 c) above which a direction is resolved at
  noise level eta, as a line across the spectrum's plot (the disk's prior; `_drawn`'s is
  narrower);
- pictures of the free square: `std-<case>-<eta>-<p>.png` (0 to 1), `corr-<case>-<eta>-<p>-<q>.png`
  (-1 to 1), `resolved-<survey>-<eta>-<p>.png` (R a over the contrast, -1 to 1), `error-<survey>-<p>.png`
  (the inversion's error over the contrast), `truth-<case>-<p>.png` and `error-<case>-<p>.png`
  for `_drawn` (over 2.5 times its prior's standard deviation), `eigen-<case>-<i>-<p>.png`
  (scaled by the vector's largest magnitude);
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

PARAMETERS = ["vp", "vs", "rho"]
PAIRS = [("vp", "vs"), ("vp", "rho"), ("vs", "rho")]
CONTRAST = 0.2
# The free square around the disk: nodes 40 to 120 of the 161 along x and z.
LO, HI = 40, 121


def test_command() -> list[str]:
    """`cargo test` where there is cargo; else the test's binary built beside the solver first
    on PATH (`--no-build`), in its `deps/` or beside it."""
    if shutil.which("cargo"):
        return ["cargo", "test", "--release", "--test", "hessian_posterior", "--"]
    solver = shutil.which("vibe-rations")
    home = Path(solver).resolve().parent if solver else Path("target/release")
    built = sorted((p for d in (home, home / "deps") for p in d.glob("hessian_posterior*")
                    if p.is_file() and not p.suffix), key=lambda p: p.stat().st_mtime)
    if not built:
        sys.exit(f"no cargo, and no hessian_posterior test built in {home} or its deps/")
    return [str(built[-1])]


def run(raw: Path, threads: int, cases: list[str]) -> None:
    env = dict(os.environ, VIBE_RATIONS_REPORT_RAW=str(raw), RAYON_NUM_THREADS=str(threads))
    test = test_command()
    flags = ["--ignored", "--exact", "--nocapture", "--test-threads", "1"]
    (raw / "logs").mkdir(parents=True, exist_ok=True)
    running = []
    for case in cases:
        log = open(raw / "logs" / f"{case}.log", "w")
        running.append((case, subprocess.Popen(test + flags + [case], env=env, stdout=log,
                                                stderr=subprocess.STDOUT)))
    failed = [case for case, p in running if p.wait() != 0]
    if failed:
        sys.exit(f"failed: {', '.join(failed)}")


def crop(values, nx: int, blank: float) -> list[list[float]]:
    """The free square, with `blank` where a map has no value (NaN, off the free nodes)."""
    return [[blank if math.isnan(v) else v
             for v in (values[k * nx + i] for i in range(LO, HI))] for k in range(LO, HI)]


def picture(src: Path, dst: Path, lo: float, hi: float, colormap: str, blank: float,
            scale: float = 1.0) -> None:
    shape, v = reportlib.load_npy(src)
    nx = shape[-1]
    rows = crop([x / scale for x in v], nx, blank)
    reportlib.write_png(dst, rows, lo, hi, colormap, scale=2)


def reduce(raw: Path, data: Path, cases: list[str]) -> None:
    data.mkdir(parents=True, exist_ok=True)
    values: dict[str, object] = {}
    for case in cases:
        survey, key = case.split("_")
        out = json.loads((raw / case / "posterior.json").read_text())
        for k in ("rank", "kept", "shots", "receivers", "unknowns", "threads", "shift",
                  "misfit", "seconds", "products_seconds", "prior_std", "smoothing"):
            values[f"{key}_{k}"] = out[k]
        values[f"{key}_product_seconds"] = out["products_seconds"] / out["rank"]
        for region in ("target", "free"):
            for s, v in out["model_scores"][region].items():
                values[f"{key}_model_{region}_{s}"] = v

        # The spectrum, thinned for the plot.
        lines = (raw / case / "spectrum.csv").read_text().splitlines()[1:]
        rows = [[float(x) for x in l.split(",")] for l in lines]
        reportlib.write_csv(data / f"spectrum-{case}.csv", ["rank", "mu", "vp", "vs", "rho"],
                            [rows[i] for i in reportlib.thin(len(rows), 400)])
        values[f"{key}_mu_largest"] = rows[0][1]
        values[f"{key}_mu_smallest"] = rows[-1][1]
        for p in PARAMETERS:
            # The rank from which p makes up a tenth of the eigenvectors, over 8 ranks.
            col = 2 + PARAMETERS.index(p)
            share = [sum(r[col] for r in rows[i:i + 8]) / 8 for i in range(len(rows) - 7)]
            first = next((i + 1 for i, s in enumerate(share) if s >= 0.1), None)
            values[f"{key}_first_rank_{p}"] = first if first is not None else "none"

        blocks = [json.loads(l) for l in (raw / case / "nystrom.jsonl").read_text().splitlines()]
        reportlib.write_csv(data / f"nystrom-{case}.csv", ["rank", "left_out_trace", "seconds"],
                            [[b["rank"], b["left_out_trace"] if b["left_out_trace"] is not None
                              else float("nan"), b["seconds"]] for b in blocks])

        table = []
        for eta, level in sorted(out["levels"].items(), key=lambda item: int(item[0])):
            row = [int(eta), level["dof"]] + [level[f"dof_{p}"] for p in PARAMETERS]
            row += [level[f"std_{p}_target"] for p in PARAMETERS]
            row += [level[f"corr_{p}_{q}_target"] for p, q in PAIRS]
            for k, v in level.items():
                if isinstance(v, float) or k == "left_out_dof":
                    values[f"{key}_{eta}_{k}"] = v
            if "resolved" in level:
                r = level["resolved"]["target"]
                row += [r["vp_error"], r["vs_error"], r["rho_crosstalk"]]
                for region in ("target", "free"):
                    for s, v in level["resolved"][region].items():
                        values[f"{key}_{eta}_resolved_{region}_{s}"] = v
            if "z" in level:
                for name, z in level["z"].items():
                    for s, v in z.items():
                        values[f"{key}_{eta}_z_{name}_{s}"] = v
            table.append(row)
        header = (["eta", "dof"] + [f"dof_{p}" for p in PARAMETERS]
                  + [f"std_{p}" for p in PARAMETERS] + [f"corr_{p}_{q}" for p, q in PAIRS])
        if key == "start":
            header += ["resolved_vp_error", "resolved_vs_error", "resolved_rho_crosstalk"]
        reportlib.write_csv(data / f"levels-{case}.csv", header, table)

        rows = [[c["rank"], c["mu"], c["gauss_newton"], c["full"], c["full"] / c["gauss_newton"]]
                for c in out["curvature"]]
        reportlib.write_csv(data / f"curvature-{case}.csv",
                            ["rank", "mu", "gauss_newton", "full", "ratio"], rows)
        if rows:
            ratios = [r[4] for r in rows]
            values[f"{key}_curvature_ratio_min"] = min(ratios)
            values[f"{key}_curvature_ratio_max"] = max(ratios)
            values[f"{key}_curvature_ratio_first"] = ratios[0]

        # Pictures.
        d = raw / case
        for eta in out["levels"]:
            if key != "drawn":
                values[f"threshold_{eta}"] = 1.0 / out["levels"][eta]["weight"]
            for p in PARAMETERS:
                picture(d / f"std-{eta}-{p}.npy", data / f"std-{case}-{eta}-{p}.png", 0.0, 1.0,
                        "viridis", 1.0)
            for p, q in PAIRS:
                picture(d / f"corr-{eta}-{p}-{q}.npy", data / f"corr-{case}-{eta}-{p}-{q}.png",
                        -1.0, 1.0, "diverging", 0.0)
            if key == "start":
                for p in PARAMETERS:
                    picture(d / f"resolved-{eta}-{p}.npy", data / f"resolved-{survey}-{eta}-{p}.png",
                            -1.0, 1.0, "diverging", 0.0)
        if key == "final":
            for p in PARAMETERS:
                picture(d / f"error-{p}.npy", data / f"error-{survey}-{p}.png", -1.0, 1.0,
                        "diverging", 0.0, CONTRAST)
        if key == "drawn":
            for p in PARAMETERS:
                for name in ("truth", "error"):
                    picture(d / f"{name}-{p}.npy", data / f"{name}-{case}-{p}.png", -1.0, 1.0,
                            "diverging", 0.0, 2.5 * out["prior_std"])
        for i in range(1, 5):
            maps = {p: d / f"eigen-{i}-{p}.npy" for p in PARAMETERS}
            if not all(m.exists() for m in maps.values()):
                continue
            peak = max(max((abs(x) for x in reportlib.load_npy(m)[1] if not math.isnan(x)),
                           default=0.0) for m in maps.values()) or 1.0
            for p, m in maps.items():
                picture(m, data / f"eigen-{case}-{i}-{p}.png", -1.0, 1.0, "diverging", 0.0, peak)
    for eta, mu in sorted((k.split("_")[1], v) for k, v in values.items()
                          if k.startswith("threshold_")):
        top = max(values[f"{case.split('_')[1]}_rank"] for case in cases)
        reportlib.write_csv(data / f"threshold-{eta}.csv", ["rank", "mu"], [[1, mu], [top, mu]])
    reportlib.write_values(data, values)


if __name__ == "__main__":
    command, raw = sys.argv[1], Path(sys.argv[2])
    if command == "run":
        run(raw, int(sys.argv[3]), sys.argv[4:])
    elif command == "reduce":
        reduce(raw, Path(sys.argv[3]), sys.argv[4:])
    else:
        sys.exit(f"unknown command {command}")
