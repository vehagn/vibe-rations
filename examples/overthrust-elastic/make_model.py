"""The elastic Overthrust section of Brossier, Operto & Virieux (2009), for replicating their
long-offset inversion (true.toml, start.toml and the controls beside them).

Reads SLIM's copy of the SEG/EAGE Overthrust model (../overthrust-l2/fetch.sh puts it in
data/overthrust: squared slowness in s^2/km^2, 207 x 801 x 801 at 25 m, the model's 187 samples
down under 20 rows of water, which are dropped) and writes, beside this script, (nz, nx)
sections of the grid with its 16-node absorbing layers at the sides and bottom (none on top,
where the free surface is), edge values carried into them:

  25m/        the truth: vp as the model has it along x at y = 10 km (the 401st of 801
              samples; the paper doesn't say which section it took), vs = vp / 1.71 (their
              Poisson's ratio of 0.24), density 1000 kg/m^3 everywhere (theirs is uniform and
              known)
  25m-start/  the start: vp smoothed by a Gaussian of 500 m standard deviation along both
              axes (theirs: "a 2D Gaussian of 500 m", whose convention the text doesn't give;
              ours is the repository's, `extrude --smooth`), vs from it as above, the same
              density

Prints what it read and wrote and the start's errors against the truth. Usage: python3
make_model.py [data/overthrust/overthrust_3D_true_model.h5] (numpy and h5py), or python3
make_model.py --section <section.npy>, a (187, 801) section in m/s, to make the files from a
section already cut (numpy alone).
"""
import os
import sys

import numpy as np

PML = 16
H = 25.0
Y_INDEX = 400  # y = 10 km, the middle of the model
VP_OVER_VS = 1.71  # Poisson's ratio 0.24: sqrt((2 - 2 * 0.24) / (1 - 2 * 0.24)) = 1.7097
RHO = 1000.0
SMOOTH = 500.0  # m, the Gaussian's standard deviation
here = os.path.dirname(os.path.abspath(__file__))


def read(path):
    """vp in m/s as (depth, crossline, inline), whatever SLIM's file stores (as
    ../overthrust-l2/make_model.py reads it)."""
    import h5py

    with h5py.File(path, "r") as f:
        found = {}

        def keep(k, v):
            if isinstance(v, h5py.Dataset):
                found[k] = v

        f.visititems(keep)
        name = max((k for k, v in found.items() if len(v.shape) == 3), key=lambda k: found[k].size)
        a = np.asarray(found[name][...], dtype=np.float64)
    print(f"read {name} {a.shape}, {a.min():.6g} to {a.max():.6g}")
    depth = [n for n in a.shape if n != 801]
    if a.shape.count(801) != 2 or depth[0] not in (187, 207):
        sys.exit(f"expected 801 x 801 x 187 (or 207 with the water), got {a.shape}")
    if a.shape[0] != depth[0]:  # depth last: Julia's (inline, crossline, depth) read in C order
        a = a.transpose(2, 1, 0)
    if a.max() < 1.0:  # squared slowness, s^2/km^2
        a = 1.0 / np.sqrt(a) * 1000.0
    elif a.max() < 100.0:  # km/s
        a = a * 1000.0
    if a.shape[0] == 207:  # SLIM's 20 rows of water on top
        water = a[:20]
        if np.abs(water - 1500.0).max() > 1.0:
            sys.exit(f"the top 20 rows aren't water: {water.min():.1f} to {water.max():.1f} m/s")
        a = a[20:]
    print(f"vp {a.shape} (depth, crossline, inline): {a.min():.1f} to {a.max():.1f} m/s")
    return a


def smooth(v, sigma):
    """v smoothed by a Gaussian of standard deviation `sigma` nodes along both axes, its
    edge values carried beyond it."""
    r = int(np.ceil(3.0 * sigma))
    w = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    w /= w.sum()
    p = np.pad(v, r, mode="edge")
    p = np.apply_along_axis(lambda c: np.convolve(c, w, mode="valid"), 0, p)
    return np.apply_along_axis(lambda c: np.convolve(c, w, mode="valid"), 1, p)


def write(directory, vp):
    """vp, vp / 1.71 and the density, padded at the sides and bottom only."""
    os.makedirs(directory, exist_ok=True)
    vp = np.pad(vp, ((0, PML), (PML, PML)), mode="edge")
    arrays = {"vp": vp, "vs": vp / VP_OVER_VS, "rho": np.full_like(vp, RHO)}
    for name, a in arrays.items():
        np.save(os.path.join(directory, f"{name}.npy"), np.ascontiguousarray(a, dtype=np.float32))
    print(f"{directory}: {vp.shape}, vp {vp.min():.1f} to {vp.max():.1f} m/s, "
          f"vs {vp.min() / VP_OVER_VS:.1f} to {vp.max() / VP_OVER_VS:.1f} m/s")


def errors(v, t):
    """The start's relative errors against the truth: mean |dv|/v, rms of dv/v, ||dv||/||v||."""
    d = (v - t) / t
    return {"mean_abs": float(np.mean(np.abs(d))), "rms": float(np.sqrt(np.mean(d ** 2))),
            "norm": float(np.linalg.norm(v - t) / np.linalg.norm(t))}


if len(sys.argv) > 2 and sys.argv[1] == "--section":
    section = np.load(sys.argv[2]).astype(np.float64)
    if section.shape != (187, 801):
        sys.exit(f"expected a (187, 801) section, got {section.shape}")
else:
    path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        here, "../../data/overthrust/overthrust_3D_true_model.h5")
    section = read(path)[:, Y_INDEX, :]
print(f"section at y = {Y_INDEX * H / 1000:g} km: {section.shape}, "
      f"vp {section.min():.1f} to {section.max():.1f} m/s")
start = smooth(section, SMOOTH / H)
write(os.path.join(here, "25m"), section)
write(os.path.join(here, "25m-start"), start)
print("the start's errors in vp (and vs):", errors(start, section))
