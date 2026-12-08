"""Local error bars on LOH.1's section (studies/local_posterior.rs) against the whole section's
(hessian/posterior-loh1's profiles).

    python3 report/experiments/hessian/local_posterior.py run {raw} <threads>
    python3 report/experiments/hessian/local_posterior.py reduce {raw} {data}

`run` runs `local_500`, `local_1500` and `local_2500` one after another on `<threads>`
threads (0: every core), each a 500 m window at that depth with halos of 0, 500 and 1000 m;
with `POSTERIOR_DEVICE=cuda` in the environment its runs step on the GPU. Without cargo it
runs the test built beforehand beside the solver (`cargo test --release --test
local_posterior --no-run`).

Written by `reduce`:
- `compare-<eta>.csv`: per window depth and halo, the window's mean posterior standard
  deviation over the prior's for vp, vs and rho, and the whole section's over the same depths
  (its profiles average the middle 4 km; the section is layered, so the window's middle 500 m
  stands for them), and their ratios;
- `values.json`: the same at every level, with each run's rank, products and time.
"""

from __future__ import annotations

import csv
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

PARAMETERS = ["vp", "vs", "rho"]
DEPTHS = [500, 1500, 2500]
HALOS = [0, 500, 1000]
GLOBAL = Path(__file__).resolve().parents[2] / "data" / "hessian" / "posterior-loh1"


def test_command() -> list[str]:
    """`cargo test` where there is cargo; else the test's binary built beside the solver first
    on PATH (`--no-build`), in its `deps/` or beside it."""
    if shutil.which("cargo"):
        return ["cargo", "test", "--release", "--test", "local_posterior", "--"]
    solver = shutil.which("vibe-rations")
    home = Path(solver).resolve().parent if solver else Path("target/release")
    built = sorted((p for d in (home, home / "deps") for p in d.glob("local_posterior*")
                    if p.is_file() and not p.suffix), key=lambda p: p.stat().st_mtime)
    if not built:
        sys.exit(f"no cargo, and no local_posterior test built in {home} or its deps/")
    return [str(built[-1])]


def run(raw: Path, threads: int) -> None:
    env = dict(os.environ, VIBE_RATIONS_REPORT_RAW=str(raw), RAYON_NUM_THREADS=str(threads))
    flags = ["--ignored", "--exact", "--nocapture", "--test-threads", "1"]
    (raw / "logs").mkdir(parents=True, exist_ok=True)
    for depth in DEPTHS:
        case = f"local_{depth}"
        with open(raw / "logs" / f"{case}.log", "w") as log:
            if subprocess.run(test_command() + flags + [case], env=env, stdout=log,
                              stderr=subprocess.STDOUT).returncode != 0:
                sys.exit(f"failed: {case}")


def profile(path: Path) -> dict[float, dict[str, float]]:
    with open(path) as f:
        return {float(r["depth"]): {k: float(v) for k, v in r.items()} for r in csv.DictReader(f)}


def reduce(raw: Path, data: Path) -> None:
    data.mkdir(parents=True, exist_ok=True)
    values: dict[str, object] = {}
    etas = None
    for depth in DEPTHS:
        for halo in HALOS:
            out = json.loads((raw / f"{depth}-{halo}" / "posterior.json").read_text())
            key = f"d{depth}_h{halo}"
            for k in ("rank", "kept", "free_nodes", "products_seconds", "seconds"):
                values[f"{key}_{k}"] = out[k]
            etas = sorted(out["levels"], key=int)
    for eta in etas:
        whole = profile(GLOBAL / f"profile-{eta}.csv")
        rows = []
        for depth in DEPTHS:
            for halo in HALOS:
                d = raw / f"{depth}-{halo}"
                level = json.loads((d / "posterior.json").read_text())["levels"][eta]
                window = profile(d / f"profile-{eta}.csv")
                key = f"d{depth}_h{halo}_{eta}"
                values[f"{key}_dof"] = level["dof"]
                values[f"{key}_left_out_dof"] = level["left_out_dof"]
                row = [depth, halo]
                for p in PARAMETERS:
                    local = level[f"std_{p}"]
                    reference = sum(whole[z][f"std_{p}"] for z in window) / len(window)
                    values[f"{key}_std_{p}"] = local
                    values[f"{key}_whole_std_{p}"] = reference
                    values[f"{key}_ratio_{p}"] = local / reference
                    row += [local, reference, local / reference]
                rows.append(row)
        header = ["depth", "halo"] + [f"{s}_{p}" for p in PARAMETERS
                                      for s in ("local", "whole", "ratio")]
        reportlib.write_csv(data / f"compare-{eta}.csv", header, rows)
    reportlib.write_values(data, values)


if __name__ == "__main__":
    command, raw = sys.argv[1], Path(sys.argv[2])
    if command == "run":
        run(raw, int(sys.argv[3]))
    elif command == "reduce":
        reduce(raw, Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
