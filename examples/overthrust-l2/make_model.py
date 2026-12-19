"""The SEG/EAGE Overthrust model for the L2 baselines of Alfarhan et al. (2026), section 3.3.

Reads SLIM's copy of the model (fetch.sh: data/overthrust/overthrust_3D_true_model.h5, squared
slowness in s^2/km^2, 207 x 801 x 801 at 25 m: the model's 187 samples down under 20 rows of
water, which are dropped and made again here) and writes, beside this script, the model files of true-2d.toml,
start-2d.toml, true-3d.toml and start-3d.toml: (nz, nx) sections and (nz, ny, nx) volumes of
the grid with its 16-node absorbing layers on every side, edge values carried into them.

  25m/, 25m-start/  the 2D section: the paper's 456th slice along y (y = 11.375 km), its first
                    501 samples along x (12.5 km), 187 down, under 500 m of water (20 nodes)
  50m/, 50m-start/  the 3D part: the top 180 samples down, the first 280 along y and 400 along
                    x, every other one (200 x 140 x 90 at 50 m), under 500 m of water (10 nodes)

The truth is vp as the model has it, 1500 m/s in the water. The start is the paper's
laterally invariant linear profile v(z): 1500 m/s in the water, then 2000 m/s at the water's
bottom to 6000 m/s at the model's bottom, our reading of its Figures 9 and 13, which give no
numbers. Acoustic: vs = 0 and rho = 1000 everywhere. Prints what it read and wrote, and the
start's relative errors against the truth (vp_error.py's measures). Usage: python3
make_model.py [data/overthrust/overthrust_3D_true_model.h5] (numpy and h5py).
"""
import os
import sys

import h5py
import numpy as np

PML = 16
WATER = 500.0
TOP, BOTTOM = 2000.0, 6000.0
here = os.path.dirname(os.path.abspath(__file__))
path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
    here, "../../data/overthrust/overthrust_3D_true_model.h5")


def read(path):
    """vp in m/s as (depth, crossline, inline), whatever SLIM's file stores."""
    with h5py.File(path, "r") as f:
        found = {}

        def keep(k, v):
            if isinstance(v, h5py.Dataset):
                found[k] = v

        f.visititems(keep)
        for k, v in found.items():
            print(f"  {k}: {v.shape} {v.dtype}", flush=True)
        name = max((k for k, v in found.items() if len(v.shape) == 3), key=lambda k: found[k].size)
        a = np.asarray(found[name][...], dtype=np.float64)
        extra = {k: np.asarray(v[...]) for k, v in found.items() if v.size <= 3}
    print(f"read {name} {a.shape}, {a.min():.6g} to {a.max():.6g}; small arrays: {extra}")
    depth = [n for n in a.shape if n != 801]
    if a.shape.count(801) != 2 or depth[0] not in (187, 207):
        sys.exit(f"expected 801 x 801 x 187 (or 207 with the water), got {a.shape}")
    if a.shape[0] != depth[0]:  # depth last: Julia's (inline, crossline, depth) read in C order
        a = a.transpose(2, 1, 0)
    if a.max() < 1.0:  # squared slowness, s^2/km^2
        a = 1.0 / np.sqrt(a) * 1000.0
        print("  read as squared slowness in s^2/km^2")
    elif a.max() < 100.0:  # km/s
        a = a * 1000.0
        print("  read as km/s")
    if a.shape[0] == 207:  # SLIM's copy has 500 m of water on top already: 20 rows at 25 m
        water = a[:20]
        if np.abs(water - 1500.0).max() > 1.0:
            sys.exit(f"the top 20 rows aren't water: {water.min():.1f} to {water.max():.1f} m/s")
        a = a[20:]
        print("  dropped the file's 20 rows of water (with_water puts them back)")
    print(f"vp {a.shape} (depth, crossline, inline): {a.min():.1f} to {a.max():.1f} m/s")
    return a


def with_water(v, h):
    """v (depth first) under 500 m of water."""
    rows = int(round(WATER / h))
    water = np.full((rows,) + v.shape[1:], 1500.0)
    return np.concatenate([water, v], axis=0), rows


def start_like(v, rows, h):
    """The linear profile on v's grid: water above `rows`, then TOP to BOTTOM."""
    nz = v.shape[0]
    z = np.arange(nz) * h
    p = TOP + (BOTTOM - TOP) * (z - rows * h) / ((nz - 1) * h - rows * h)
    p[:rows] = 1500.0
    return np.broadcast_to(p.reshape((nz,) + (1,) * (v.ndim - 1)), v.shape).copy()


def errors(v, t, rows):
    """The relative errors vp_error.py prints: over the model and below the water."""
    out = {}
    for where, s in (("all", slice(None)), ("rock", slice(rows, None))):
        d, tt = v[s] - t[s], t[s]
        out[f"norm_{where}"] = float(np.linalg.norm(d) / np.linalg.norm(tt))
        out[f"rms_{where}"] = float(np.sqrt(np.mean((d / tt) ** 2)))
    return out


def write(directory, vp):
    os.makedirs(directory, exist_ok=True)
    vp = np.ascontiguousarray(np.pad(vp, PML, mode="edge"), dtype=np.float32)
    np.save(os.path.join(directory, "vp.npy"), vp)
    np.save(os.path.join(directory, "vs.npy"), np.zeros_like(vp))
    np.save(os.path.join(directory, "rho.npy"), np.full_like(vp, 1000.0))
    print(f"{directory}: {vp.shape}, {vp.min():.1f} to {vp.max():.1f} m/s")


v = read(path)
# 2D: the 456th slice along y, 501 samples along x from the first.
section, rows = with_water(v[:, 455, :501], 25.0)
start = start_like(section, rows, 25.0)
write(os.path.join(here, "25m"), section)
write(os.path.join(here, "25m-start"), start)
print("2D start's errors:", errors(start, section, rows))
# 3D: the top 180 down, the first 280 along y and 400 along x, every other one.
part, rows = with_water(v[0:180:2, 0:280:2, 0:400:2], 50.0)
start = start_like(part, rows, 50.0)
write(os.path.join(here, "50m"), part)
write(os.path.join(here, "50m-start"), start)
print("3D start's errors:", errors(start, part, rows))
