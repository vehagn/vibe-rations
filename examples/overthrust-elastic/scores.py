"""How far an inversion's models are from the truth, as Brossier et al. (2009) score theirs
and as our studies do: python3 scores.py <inversion's output dir> (numpy). For the model the
directory holds (vp.npy, vs.npy) and every copy in its iterations/ (vp_NNN.npy, vs_NNN.npy, as
the queue keeps them), and for the start, inside the absorbing layers at the sides and
bottom: the mean of |m - m_true| / m_true, the RMS of (m - m_true) / m_true, and
||m - m_true|| / ||m_true||. The paper's eq. 12 is printed as (1/N) ||(m - m_true) / m_true||_2,
which taken literally would be near 1e-4 at errors of a few per cent on their 265,675 cells, so
it must be one of the first two; its best run ended at 0.0503 for vp and 0.0539 for vs. Then
the RMS in three depth bands, so that a run that fits the shallow part alone shows as such.
"""
import glob
import os
import sys

import numpy as np

PML = 16
H = 25.0
here = os.path.dirname(os.path.abspath(__file__))
BANDS = [(0.0, 1500.0), (1500.0, 3000.0), (3000.0, 4675.0)]


def load(path):
    a = np.squeeze(np.load(path)).astype(np.float64)
    return a[:-PML, PML:-PML]


def scores(m, t):
    d = (m - t) / t
    return np.mean(np.abs(d)), np.sqrt(np.mean(d ** 2)), np.linalg.norm(m - t) / np.linalg.norm(t)


truth = {p: load(os.path.join(here, "25m", f"{p}.npy")) for p in ("vp", "vs")}
models = [("start", {p: load(os.path.join(here, "25m-start", f"{p}.npy")) for p in ("vp", "vs")})]
out = sys.argv[1]
for f in sorted(glob.glob(os.path.join(out, "iterations", "vp_*.npy"))):
    n = os.path.basename(f)[3:-4]
    models.append((f"it {n}", {"vp": load(f), "vs": load(f.replace("vp_", "vs_"))}))
if os.path.isfile(os.path.join(out, "vp.npy")):
    models.append(("now", {p: load(os.path.join(out, f"{p}.npy")) for p in ("vp", "vs")}))
z = np.arange(truth["vp"].shape[0]) * H
print(f"{'model':>8}  {'vp mean':>8} {'vp rms':>7} {'vp norm':>8}  {'vs mean':>8} {'vs rms':>7} "
      f"{'vs norm':>8}  " + "  ".join(f"rms {a / 1000:g}-{b / 1000:g} km vp|vs" for a, b in BANDS))
for name, m in models:
    cells = [f"{name:>8} "]
    for p in ("vp", "vs"):
        a, r, n = scores(m[p], truth[p])
        cells.append(f" {a:8.4f} {r:7.4f} {n:8.4f} ")
    for a, b in BANDS:
        rows = (z >= a) & (z < b)
        cells.append("  " + " | ".join(f"{scores(m[p][rows], truth[p][rows])[1]:.4f}"
                                     for p in ("vp", "vs")).rjust(20))
    print("".join(cells))
