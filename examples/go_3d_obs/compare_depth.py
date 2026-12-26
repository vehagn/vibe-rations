"""The GO_3D_OBS elastic inversion's model against the truth, by depth below the seabed.

Usage: python3 -I compare_depth.py TRUE_DIR START_DIR RESULT_DIR NX NZ SPACING LAYER FIXED_ABOVE

Each directory holds vp.npy and vs.npy, float32 or float64, nx * nz values with x fastest
(a section (nz, nx) or a grid (nz, 1, nx)). Standard library alone, so it runs on any host.
Water is where the truth's vs is 0; the seabed of a column is its first node below that.
Nodes in the absorbing layers (LAYER nodes at the sides and the bottom) and above FIXED_ABOVE
(held by the inversion) are left out of the statistics but not out of the extremes' search.

For each band and parameter: n, the start's and the result's rms relative error against the
truth, their ratio (below 1: the inversion brought the model closer), and the cosine between
the update (result - start) / start and the true update (truth - start) / start.
"""
import array
import ast
import math
import struct
import sys

BANDS = [0, 250, 500, 1000, 2000, 4000, 8000, 16000]


def read(path, count):
    with open(path, "rb") as f:
        if f.read(6) != b"\x93NUMPY":
            raise ValueError(f"{path}: not an .npy file")
        major, _minor = f.read(2)
        size = struct.unpack("<H" if major == 1 else "<I", f.read(2 if major == 1 else 4))[0]
        header = ast.literal_eval(f.read(size).decode("latin1"))
        code = {"<f4": "f", "<f8": "d"}.get(header["descr"])
        if code is None or header.get("fortran_order"):
            raise ValueError(f"{path}: {header}")
        values = array.array(code)
        values.frombytes(f.read())
    if len(values) != count:
        raise ValueError(f"{path}: {len(values)} values, not {count} (shape {header['shape']})")
    return header["shape"], values


def band_name(i):
    if i < 0:
        return "water"
    if i + 1 < len(BANDS):
        return f"{BANDS[i]}-{BANDS[i + 1]} m"
    return f"{BANDS[i]} m on"


def main():
    true_dir, start_dir, result_dir = sys.argv[1:4]
    nx, nz = int(sys.argv[4]), int(sys.argv[5])
    h, layer, fixed_above = float(sys.argv[6]), int(sys.argv[7]), float(sys.argv[8])
    n = nx * nz
    model = {}
    for name, d in (("true", true_dir), ("start", start_dir), ("result", result_dir)):
        for p in ("vp", "vs"):
            shape, model[name, p] = read(f"{d}/{p}.npy", n)
            print(f"{name} {p}: shape {tuple(shape)}")
    tvs = model["true", "vs"]
    seabed = []
    for i in range(nx):
        k = 0
        while k < nz and tvs[k * nx + i] == 0.0:
            k += 1
        seabed.append(k)
    deep = [k for k in seabed[layer:nx - layer]]
    print(f"seabed (truth): {min(deep) * h:.0f} to {max(deep) * h:.0f} m between the side layers")

    # sums[(p, band)] = [n, start err^2, result err^2, u.w, u.u, w.w, sum u, sum w]
    sums = {}
    extremes = {}  # (p, where) -> [(ratio, i, k)] min and max
    leaked = 0
    for k in range(nz):
        z = k * h
        for i in range(nx):
            j = k * nx + i
            inside = layer <= i < nx - layer and k < nz - layer
            free = inside and z > fixed_above
            depth = (k - seabed[i]) * h
            if depth < 0:
                b = -1
            else:
                b = 0
                while b + 1 < len(BANDS) and depth >= BANDS[b + 1]:
                    b += 1
            for p in ("vp", "vs"):
                t, s, r = model["true", p][j], model["start", p][j], model["result", p][j]
                if s == 0.0:
                    if r != 0.0:
                        print(f"{p} at ({i * h:.0f}, {z:.0f}) m: start 0, result {r}")
                    continue
                if p == "vs" and t == 0.0:
                    leaked += 1
                q = r / s
                for where in ("all", "inside" if free else None):
                    if where is None:
                        continue
                    e = extremes.setdefault((p, where), [(q, i, k), (q, i, k)])
                    if q < e[0][0]:
                        e[0] = (q, i, k)
                    if q > e[1][0]:
                        e[1] = (q, i, k)
                if not free or t == 0.0:
                    continue
                u, w = (r - s) / s, (t - s) / s
                a = sums.setdefault((p, b), [0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0, 0])
                a[0] += 1
                a[1] += ((s - t) / t) ** 2
                a[2] += ((r - t) / t) ** 2
                a[3] += u * w
                a[4] += u * u
                a[5] += w * w
                a[6] += u
                a[7] += w
                a[8] += abs(u) > 0.2
                a[9] += abs(u) > 0.01
    print(f"water nodes (truth's vs 0) where the start's vs isn't 0: {leaked}")
    print()
    print("param band          nodes   start_rms  result_rms  ratio   cos(update,true)  "
          "mean_update mean_true  moved>1%  moved>20%")
    for p in ("vp", "vs"):
        total = [0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0, 0]
        for b in range(-1, len(BANDS)):
            a = sums.get((p, b))
            if not a:
                continue
            if b >= 0:
                total = [x + y for x, y in zip(total, a)]
            report(p, band_name(b), a)
        report(p, "rock, all", total)
    print()
    for (p, where), (low, high) in sorted(extremes.items()):
        for label, (q, i, k) in (("smallest", low), ("largest", high)):
            j = k * nx + i
            t, s = model["true", p][j], model["start", p][j]
            depth = (k - seabed[i]) * h
            print(f"{p} {where:6s} {label} result/start {q:.4f} at x {i * h:.0f} m, z {k * h:.0f} m "
                  f"({depth:+.0f} m from the seabed), start {s:.1f}, truth {t:.1f}, "
                  f"truth/start {t / s:.4f}")


def report(p, name, a):
    count = a[0]
    if count == 0:
        return
    start, result = math.sqrt(a[1] / count), math.sqrt(a[2] / count)
    cos = a[3] / math.sqrt(a[4] * a[5]) if a[4] > 0 and a[5] > 0 else float("nan")
    print(f"{p:5s} {name:13s} {count:8d}  {start:9.4f}  {result:10.4f}  {result / start if start > 0 else float('nan'):6.3f}  "
          f"{cos:+16.3f}  {a[6] / count:+11.4f} {a[7] / count:+9.4f}  "
          f"{a[9] / count:7.1%}  {a[8] / count:8.2%}")


if __name__ == "__main__":
    main()
