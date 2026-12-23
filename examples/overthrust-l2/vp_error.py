"""How far an inversion's models are from the truth: `python3 vp_error.py <iterations dir>
<true vp.npy>`, for each vp_NNN.npy (or vp.npy) in the directory, inside the 16-node layers,
||v - v_true|| / ||v_true|| and the RMS of (v - v_true) / v_true, over the model and below the
water (the paper's 500 m; the water is held fixed). A 2D section is compared whatever axis of
one node its files carry (`invert` writes (nz, 1, nx)). numpy only."""
import glob
import os
import sys

import numpy as np

PML = 16
truth = np.squeeze(np.load(sys.argv[2])).astype(np.float64)
inner = tuple(slice(PML, n - PML) if n > 1 else slice(None) for n in truth.shape)
t = truth[inner]
rows = int(np.argmax(np.all(t.reshape(t.shape[0], -1) != 1500.0, axis=1)))
files = sorted(glob.glob(os.path.join(sys.argv[1], "vp_*.npy"))) or [os.path.join(sys.argv[1], "vp.npy")]
print(f"{'model':>12} {'norm, all':>10} {'norm, rock':>10} {'rms, all':>10} {'rms, rock':>10}")
for f in files:
    v = np.squeeze(np.load(f)).astype(np.float64)[inner]
    row = []
    for s in (slice(None), slice(rows, None)):
        d, tt = v[s] - t[s], t[s]
        row.append((np.linalg.norm(d) / np.linalg.norm(tt), np.sqrt(np.mean((d / tt) ** 2))))
    print(f"{os.path.basename(f):>12} {row[0][0]:10.4f} {row[1][0]:10.4f} {row[0][1]:10.4f} {row[1][1]:10.4f}")
