"""Local error bars on 2D sections of Marmousi2 and Gullfaks at the true model
(studies/section_posterior.rs): a 500 m window in the section's middle at three depths, with halos
of 0, 1000 and 1500 m around it, the rest held at the truth.

    python3 report/experiments/hessian/section_posterior.py run {raw} <section> <threads>
    python3 report/experiments/hessian/section_posterior.py reduce {raw} {data} <section>

`run` runs `<section>_<depth>` for each depth, one after another, on `<threads>` threads (0:
every core). For Gullfaks it then runs the 1 km halo at 1500 m again with 768 products
(`POSTERIOR_RANK`), to check that 384 are enough. Marmousi2's model files come from `just
marmousi2`. Gullfaks's configuration is `$GULLFAKS_CONFIG` (by default
`out/gullfaks/gullfaks-true.toml`), and its model stays out of the repository. With
`POSTERIOR_DEVICE=cuda` in the environment the runs step on the GPU. Without cargo it runs the
test built beforehand beside the solver (`cargo test --release --test section_posterior
--no-run`, or `just mac-test section_posterior` for a Mac).

Written by `reduce`:
- `profile-<depth>-<halo>.csv`: the window's standard deviation over the prior's by depth at
  100% noise, and the correlations of the parameters at a node;
- `std-<depth>-<halo>-<p>.png`: the standard deviation over the prior's at 100% noise over the
  free nodes, 0 to 1 in viridis, and `corr-<depth>-<halo>-vp-rho.png`, the correlation of vp
  and rho at a node, -1 to 1 in the diverging map; each cut to the free nodes' rectangle;
- `values.json`: per depth and halo, the window's mean standard deviations and correlations,
  the degrees of freedom resolved and the bound on those left out at every noise level, with
  the free nodes, products and times, and where the maps lie (`_left`, `_right`, `_top`,
  `_bottom`: the outer nodes' cells' edges, m); the window alone's and the 1.5 km halo's error
  bars over the 1 km halo's; the check of the cap, for Gullfaks; and the survey.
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
PAIRS = ["vp_vs", "vp_rho", "vs_rho"]
DEPTHS = {"marmousi2": [750, 1500, 2500], "gullfaks": [750, 1500, 2250]}
HALOS = [0, 1000, 1500]
# The cap's check: the depth, the halo and the products, against the default 384.
RANK_CHECK = {"gullfaks": (1500, 1000, 768)}
# Variables of the test that would change what it runs.
OVERRIDES = ["SECTION_QUICK", "SECTION_HALOS", "SECTION_CONFIG", "POSTERIOR_RANK"]


def test_command() -> list[str]:
    """`cargo test` where there is cargo; else the test's binary built beside the solver first
    on PATH (`--no-build`), in its `deps/` or beside it."""
    if shutil.which("cargo"):
        return ["cargo", "test", "--release", "--test", "section_posterior", "--"]
    solver = shutil.which("vibe-rations")
    home = Path(solver).resolve().parent if solver else Path("target/release")
    built = sorted((p for d in (home, home / "deps") for p in d.glob("section_posterior*")
                    if p.is_file() and not p.suffix), key=lambda p: p.stat().st_mtime)
    if not built:
        sys.exit(f"no cargo, and no section_posterior test built in {home} or its deps/")
    return [str(built[-1])]


def run(raw: Path, section: str, threads: int) -> None:
    if section == "gullfaks":
        config = Path(os.environ.get("GULLFAKS_CONFIG", "out/gullfaks/gullfaks-true.toml"))
        if not config.is_file():
            sys.exit(f"no Gullfaks configuration at {config}: set GULLFAKS_CONFIG")
    env = {k: v for k, v in os.environ.items() if k not in OVERRIDES}
    env |= {"VIBE_RATIONS_REPORT_RAW": str(raw), "RAYON_NUM_THREADS": str(threads)}
    flags = ["--ignored", "--exact", "--nocapture", "--test-threads", "1"]
    (raw / "logs").mkdir(parents=True, exist_ok=True)
    cases = [(f"{section}_{depth}", f"{section}_{depth}", {}) for depth in DEPTHS[section]]
    if section in RANK_CHECK:
        depth, halo, rank = RANK_CHECK[section]
        extra = {"SECTION_HALOS": str(halo), "POSTERIOR_RANK": str(rank)}
        cases.append((f"{section}_{depth}", f"{section}_{depth}-r{rank}", extra))
    for case, log_name, extra in cases:
        with open(raw / "logs" / f"{log_name}.log", "w") as log:
            if subprocess.run(test_command() + flags + [case], env=env | extra, stdout=log,
                              stderr=subprocess.STDOUT).returncode != 0:
                sys.exit(f"failed: {log_name}")


def read(path: Path) -> list[dict[str, float]]:
    with open(path) as f:
        return [{k: float(v) for k, v in r.items()} for r in csv.DictReader(f)]


def maps(d: Path, data: Path, name: str, h: float) -> dict[str, float]:
    """The case's maps at 100% noise as pictures cut to the free nodes' rectangle, and where
    the rectangle lies. The free nodes are solid nodes in a rectangle, so none are missing
    inside it on these sections; one that were would be drawn as the prior (no correlation)."""
    shape, v = reportlib.load_npy(d / "std-100-vp.npy")
    nz, nx = shape
    free = [(k, i) for k in range(nz) for i in range(nx) if not math.isnan(v[k * nx + i])]
    k0, k1 = min(k for k, _ in free), max(k for k, _ in free)
    i0, i1 = min(i for _, i in free), max(i for _, i in free)
    pictures = [(f"std-100-{p}.npy", f"std-{name}-{p}.png", 0.0, 1.0, "viridis", 1.0)
                for p in PARAMETERS]
    pictures.append(("corr-100-vp-rho.npy", f"corr-{name}-vp-rho.png", -1.0, 1.0, "diverging",
                     0.0))
    for src, dst, lo, hi, colormap, blank in pictures:
        _, w = reportlib.load_npy(d / src)
        rows = [[blank if math.isnan(x) else x for x in w[k * nx + i0:k * nx + i1 + 1]]
                for k in range(k0, k1 + 1)]
        reportlib.write_png(data / dst, rows, lo, hi, colormap, scale=2)
    return {"left": (i0 - 0.5) * h, "right": (i1 + 0.5) * h, "top": (k0 - 0.5) * h,
            "bottom": (k1 + 0.5) * h}


def reduce(raw: Path, data: Path, section: str) -> None:
    data.mkdir(parents=True, exist_ok=True)
    values: dict[str, object] = {}
    runs = {}
    for depth in DEPTHS[section]:
        for halo in HALOS:
            d = raw / f"{section}-{depth}-{halo}"
            out = json.loads((d / "posterior.json").read_text())
            runs[depth, halo] = out
            key = f"d{depth}_h{halo}"
            for k in ("free_nodes", "window_nodes", "unknowns", "rank", "kept",
                      "products_seconds", "seconds"):
                values[f"{key}_{k}"] = out[k]
            for eta, level in out["levels"].items():
                for k in ["dof", "left_out_dof"] + [f"std_{p}" for p in PARAMETERS] + [
                        f"corr_{q}" for q in PAIRS]:
                    if level.get(k) is not None:
                        values[f"{key}_{eta}_{k}"] = level[k]
            rows = read(d / "profile-100.csv")
            header = list(rows[0])
            reportlib.write_csv(data / f"profile-{depth}-{halo}.csv", header,
                                [[r[h] for h in header] for r in rows])
            for k, v in maps(d, data, f"{depth}-{halo}", out["spacing"]).items():
                values[f"{key}_{k}"] = v

    # The window alone's and the wider halo's error bars over the 1 km halo's.
    etas = sorted(runs[DEPTHS[section][0], 0]["levels"], key=int)
    for eta in etas:
        alone, wider = {p: [] for p in PARAMETERS}, []
        for depth in DEPTHS[section]:
            level = {h: runs[depth, h]["levels"][eta] for h in HALOS}
            for p in PARAMETERS:
                a = level[0][f"std_{p}"] / level[1000][f"std_{p}"]
                w = level[1500][f"std_{p}"] / level[1000][f"std_{p}"]
                values[f"d{depth}_{eta}_alone_over_halo_{p}"] = a
                values[f"d{depth}_{eta}_wider_over_halo_{p}"] = w
                alone[p].append(a)
                wider.append(abs(w - 1))
        for p in PARAMETERS:
            values[f"{eta}_alone_over_halo_{p}_min"] = min(alone[p])
            values[f"{eta}_alone_over_halo_{p}_max"] = max(alone[p])
        values[f"{eta}_wider_change_percent"] = 100 * max(wider)

    if section in RANK_CHECK:
        depth, halo, rank = RANK_CHECK[section]
        more = json.loads((raw / f"{section}-{depth}-{halo}-r{rank}" / "posterior.json")
                          .read_text())
        base = runs[depth, halo]
        values["check_depth"], values["check_halo"] = depth, halo
        values["check_rank"], values["check_base_rank"] = more["rank"], base["rank"]
        values["check_products_seconds"] = more["products_seconds"]
        for eta in etas:
            a, b = base["levels"][eta], more["levels"][eta]
            values[f"check_{eta}_dof"] = b["dof"]
            values[f"check_{eta}_dof_change_percent"] = 100 * (b["dof"] / a["dof"] - 1)
            values[f"check_{eta}_left_out_dof"] = b["left_out_dof"]
            values[f"check_{eta}_base_left_out_dof"] = a["left_out_dof"]
            values[f"check_{eta}_std_change_percent"] = 100 * max(
                abs(b[f"std_{p}"] / a[f"std_{p}"] - 1) for p in PARAMETERS)
            values[f"check_{eta}_corr_change"] = max(
                abs(b[f"corr_{q}"] - a[f"corr_{q}"]) for q in PAIRS)

    first = runs[DEPTHS[section][0], 0]
    for k in ("shots", "receivers", "spacing", "dt", "duration", "band", "smoothing",
              "prior_std", "half", "middle", "threads", "device"):
        if k in first:
            values[k] = first[k]
    if "points" in first:
        values["points_x"], values["points_z"] = first["points"]
        values["width_km"] = (first["points"][0] - 1) * first["spacing"] / 1000
    values["depths"] = len(DEPTHS[section])
    values["products_seconds"] = sum(r["products_seconds"] for r in runs.values())
    values["product_seconds"] = values["products_seconds"] / sum(r["rank"] for r in runs.values())
    reportlib.write_values(data, values)


if __name__ == "__main__":
    command, raw = sys.argv[1], Path(sys.argv[2])
    if command == "run":
        run(raw, sys.argv[3], int(sys.argv[4]))
    elif command == "reduce":
        reduce(raw, Path(sys.argv[3]), sys.argv[4])
    else:
        sys.exit(__doc__)
