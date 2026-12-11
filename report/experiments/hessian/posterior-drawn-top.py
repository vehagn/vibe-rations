#!/usr/bin/env python3
"""The drawn truth's error over its error bars, from the top (hessian/posterior-drawn-top):
L-BFGS's error at each node in units of the posterior's standard deviation there, at 100%
noise, as pictures of the free square, so that the report's figure shows where the error
bars hold beside the truth and the error.

    python3 report/experiments/hessian/posterior-drawn-top.py {raw} {data}

It reads what posterior.py's `run` left for the case `top_drawn`: `error-<p>.npy` (the
error, relative), `std-100-<p>.npy` (the posterior's standard deviation over the prior's)
and the prior's standard deviation in `posterior.json`. The prior's variance is 1 wherever
the grid's edges are five smoothing lengths away (studies/posterior), which holds on the
free nodes, so the posterior's standard deviation is the prior's times that ratio. As a
check, the rms over the free nodes must match the study's own (`z`, `<p>_free`).

Writes `z-top_drawn-100-<p>.png` (-3 to 3).
"""

import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from posterior import PARAMETERS, crop  # noqa: E402

CASE = "top_drawn"
ETA = "100"
# The colours stop at three standard deviations.
CLIP = 3.0

raw, data = Path(sys.argv[1]) / CASE, Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)
out = json.loads((raw / "posterior.json").read_text())
prior_std = out["prior_std"]
for p in PARAMETERS:
    shape, error = reportlib.load_npy(raw / f"error-{p}.npy")
    _, ratio = reportlib.load_npy(raw / f"std-{ETA}-{p}.npy")
    z = [e / (prior_std * r) if not (math.isnan(e) or math.isnan(r)) else math.nan
         for e, r in zip(error, ratio)]
    free = [v for v in z if not math.isnan(v)]
    rms = math.sqrt(sum(v * v for v in free) / len(free))
    study = out["levels"][ETA]["z"][f"{p}_free"]["rms"]
    if abs(rms / study - 1) > 1e-3:
        sys.exit(f"{p}: rms of z over the free nodes {rms:.6g}, the study's {study:.6g}")
    reportlib.write_png(data / f"z-{CASE}-{ETA}-{p}.png", crop(z, shape[-1], 0.0),
                        -CLIP, CLIP, "diverging", scale=2)
