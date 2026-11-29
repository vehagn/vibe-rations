"""The original Marmousi (Versteeg 1994) on 15 m for the L2 baseline of Alfarhan et al. (2026).

Reads Madagascar's marmvel.hh (2301 x 751 at 4 m, m/s) and writes, as (nz, nx) sections of the
grid with its 16-node absorbing layers on every side (edge values carried into them):
  15m/{vp,vs,rho}.npy         the true model: vp sampled linearly at 15 m, vs = 0, rho = 1000
  15m-smooth/{vp,vs,rho}.npy  the start: vp under a Gaussian of sigma = 300 m (a choice: the
                              paper says only "highly smoothed")
The paper's grid is 601 x 221 at 15 m; the original model is 3000 m deep, 201 nodes at 15 m,
so ours is 601 x 201. Usage: python3 make_model.py marmvel.hh (numpy only).
"""
import os
import sys

import numpy as np

PML = 16
H = 15.0
NX, NZ = 601, 201
SIGMA = 300.0


def read_hh(path):
    raw = open(path, "rb").read()
    split = raw.index(b"\x0c\x0c\x04")
    header, data = raw[:split].decode("latin-1"), raw[split + 3:]
    keys = {}
    for token in header.replace("\n", " ").split():
        if "=" in token:
            k, v = token.split("=", 1)
            keys[k] = v.strip('"')
    n1, n2 = int(keys["n1"]), int(keys["n2"])
    d1, d2 = float(keys["d1"]), float(keys["d2"])
    fmt = keys.get("data_format", "native_float")
    dtype = ">f4" if fmt.startswith("xdr") else "<f4"
    v = np.frombuffer(data[: 4 * n1 * n2], dtype=dtype).reshape(n2, n1).T.astype(np.float64)
    return v, d1, d2  # (nz, nx), dz, dx


def resample(v, dz, dx):
    z0 = np.arange(v.shape[0]) * dz
    x0 = np.arange(v.shape[1]) * dx
    z, x = np.arange(NZ) * H, np.arange(NX) * H
    assert z[-1] <= z0[-1] + 1e-6 and x[-1] <= x0[-1] + 1e-6, (z0[-1], x0[-1])
    along_x = np.array([np.interp(x, x0, row) for row in v])
    return np.array([np.interp(z, z0, col) for col in along_x.T]).T


def gaussian(v, sigma_nodes):
    r = int(4 * sigma_nodes)
    w = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma_nodes) ** 2)
    w /= w.sum()
    for axis in (0, 1):
        p = np.pad(v, [(r, r) if a == axis else (0, 0) for a in (0, 1)], mode="edge")
        v = np.apply_along_axis(lambda s: np.convolve(s, w, mode="valid"), axis, p)
    return v


def write(directory, vp):
    os.makedirs(directory, exist_ok=True)
    # transposes and apply_along_axis can leave Fortran order, which the solver refuses
    vp = np.ascontiguousarray(np.pad(vp, PML, mode="edge"), dtype=np.float32)
    np.save(os.path.join(directory, "vp.npy"), vp)
    np.save(os.path.join(directory, "vs.npy"), np.zeros_like(vp))
    np.save(os.path.join(directory, "rho.npy"), np.full_like(vp, 1000.0))
    print(directory, vp.shape, float(vp.min()), float(vp.max()))


v, dz, dx = read_hh(sys.argv[1])
if v.max() < 100:  # km/s
    v *= 1000.0
here = os.path.dirname(os.path.abspath(__file__))
true = resample(v, dz, dx)
write(os.path.join(here, "15m"), true)
write(os.path.join(here, "15m-smooth"), gaussian(true, SIGMA / H))
