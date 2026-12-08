"""Error bars and cross-talk from the Hessian on a 2D section of LOH.1 (studies/loh1_posterior.rs):
the posterior at the true model, reduced to what the report's Hessian section reads.

    python3 report/experiments/hessian/loh1_posterior.py run {raw} <threads>
    python3 report/experiments/hessian/loh1_posterior.py reduce {raw} {data}

`run` runs the test's case `loh1_true` on `<threads>` threads (0: every core); with
`POSTERIOR_DEVICE=cuda` in the environment its runs step on the GPU. Without cargo it runs the
test built beforehand beside the solver (`cargo test --release --test loh1_posterior
--no-run`).

Written by `reduce`:
- `spectrum.csv`, `nystrom.csv`: as the disk's;
- `profile-<eta>.csv`: by depth, the posterior's standard deviation over the prior's for vp, vs
  and rho, and their same-node correlations, averaged over the middle 4 km;
- `blobs-<eta>-<p>.csv`: by depth, for a change in p shaped as the prior's correlation at the
  middle of the section, the share of it the posterior's mean recovers (`recovered`) and its
  projections onto the change in each parameter (`into_<q>`: cross-talk);
- pictures of the section inside the layers: `std-<p>.png` (0 to 1) and `corr-<p>-<q>.png`
  (-1 to 1) at 30%, `blob-<depth>-<p>-<q>.png` (a change in p at that depth, its image in q,
  over the change's peak, -1 to 1), `eigen-<i>-<p>.png` (over the vector's largest magnitude);
- `values.json`.
"""

from __future__ import annotations

import csv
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
CASE = "loh1_true"
# The section inside the layers: columns 20 to 180 of the 201, rows 0 to 60 of the 81.
X0, X1, Z1 = 20, 181, 61
BLOB_DEPTHS = [500, 1500, 2500]


def test_command() -> list[str]:
    """`cargo test` where there is cargo; else the test's binary built beside the solver first
    on PATH (`--no-build`), in its `deps/` or beside it."""
    if shutil.which("cargo"):
        return ["cargo", "test", "--release", "--test", "loh1_posterior", "--"]
    solver = shutil.which("vibe-rations")
    home = Path(solver).resolve().parent if solver else Path("target/release")
    built = sorted((p for d in (home, home / "deps") for p in d.glob("loh1_posterior*")
                    if p.is_file() and not p.suffix), key=lambda p: p.stat().st_mtime)
    if not built:
        sys.exit(f"no cargo, and no loh1_posterior test built in {home} or its deps/")
    return [str(built[-1])]


def run(raw: Path, threads: int) -> None:
    env = dict(os.environ, VIBE_RATIONS_REPORT_RAW=str(raw), RAYON_NUM_THREADS=str(threads))
    flags = ["--ignored", "--exact", "--nocapture", "--test-threads", "1"]
    (raw / "logs").mkdir(parents=True, exist_ok=True)
    with open(raw / "logs" / f"{CASE}.log", "w") as log:
        if subprocess.run(test_command() + flags + ["loh1_true"], env=env, stdout=log,
                          stderr=subprocess.STDOUT).returncode != 0:
            sys.exit(f"failed: {CASE}")


def picture(src: Path, dst: Path, lo: float, hi: float, colormap: str, blank: float,
            scale: float = 1.0) -> None:
    shape, v = reportlib.load_npy(src)
    nx = shape[-1]
    rows = [[blank if math.isnan(x) else x / scale
             for x in (v[k * nx + i] for i in range(X0, X1))] for k in range(Z1)]
    reportlib.write_png(dst, rows, lo, hi, colormap, scale=2)


def reduce(raw: Path, data: Path) -> None:
    data.mkdir(parents=True, exist_ok=True)
    d = raw / "true"
    out = json.loads((d / "posterior.json").read_text())
    values: dict[str, object] = {}
    for k in ("rank", "kept", "shots", "receivers", "unknowns", "threads", "shift", "seconds",
              "products_seconds", "prior_std", "smoothing"):
        values[k] = out[k]
    values["product_seconds"] = out["products_seconds"] / out["rank"]
    for eta, level in out["levels"].items():
        for k, v in level.items():
            values[f"{eta}_{k}"] = v
        values[f"threshold_{eta}"] = 1.0 / level["weight"]

    lines = (d / "spectrum.csv").read_text().splitlines()[1:]
    rows = [[float(x) for x in line.split(",")] for line in lines]
    reportlib.write_csv(data / "spectrum.csv", ["rank", "mu", "vp", "vs", "rho"],
                        [rows[i] for i in reportlib.thin(len(rows), 400)])
    blocks = [json.loads(line) for line in (d / "nystrom.jsonl").read_text().splitlines()]
    reportlib.write_csv(data / "nystrom.csv", ["rank", "left_out_trace", "seconds"],
                        [[b["rank"], b["left_out_trace"] if b["left_out_trace"] is not None
                          else float("nan"), b["seconds"]] for b in blocks])

    for eta in out["levels"]:
        with open(d / f"profile-{eta}.csv") as f:
            table = list(csv.reader(f))
        reportlib.write_csv(data / f"profile-{eta}.csv", table[0],
                            [[float(x) for x in row] for row in table[1:]])
        with open(d / f"blobs-{eta}.csv") as f:
            blobs = list(csv.DictReader(f))
        for p in PARAMETERS:
            picked = [b for b in blobs if b["parameter"] == p]
            reportlib.write_csv(
                data / f"blobs-{eta}-{p}.csv",
                ["depth", "recovered"] + [f"into_{q}" for q in PARAMETERS],
                [[float(b["depth"]), float(b["recovered"])]
                 + [float(b[f"into_{q}"]) for q in PARAMETERS] for b in picked])
            # The middle depth's cross-talk, for the text: each parameter's into the others.
            for b in picked:
                if float(b["depth"]) in BLOB_DEPTHS:
                    depth = int(float(b["depth"]))
                    for q in PARAMETERS:
                        values[f"{eta}_blob_{depth}_{p}_{q}"] = float(b[f"into_{q}"])

    for p in PARAMETERS:
        picture(d / f"std-30-{p}.npy", data / f"std-{p}.png", 0.0, 1.0, "viridis", 1.0)
    for p, q in PAIRS:
        picture(d / f"corr-30-{p}-{q}.npy", data / f"corr-{p}-{q}.png", -1.0, 1.0,
                "diverging", 0.0)
    for depth in BLOB_DEPTHS:
        for p in PARAMETERS:
            for q in PARAMETERS:
                picture(d / f"blob-{depth}-{p}-{q}.npy", data / f"blob-{depth}-{p}-{q}.png",
                        -1.0, 1.0, "diverging", 0.0)
    for i in range(1, 5):
        maps = [d / f"eigen-{i}-{p}.npy" for p in PARAMETERS]
        peak = max(max((abs(x) for x in reportlib.load_npy(m)[1] if not math.isnan(x)),
                       default=0.0) for m in maps) or 1.0
        for p, m in zip(PARAMETERS, maps):
            picture(m, data / f"eigen-{i}-{p}.png", -1.0, 1.0, "diverging", 0.0, peak)
    reportlib.write_values(data, values)


if __name__ == "__main__":
    command, raw = sys.argv[1], Path(sys.argv[2])
    if command == "run":
        run(raw, int(sys.argv[3]))
    elif command == "reduce":
        reduce(raw, Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
