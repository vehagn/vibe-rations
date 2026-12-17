#!/usr/bin/env python3
"""Is the long-offset Marmousi2 survey's 7 s record long enough for P and S to cross it?
Standard library only. The research log's "How long the record is" (2026-12-17).

  long_offset_record.py eikonal <dir with vp.npy, vs.npy as (nz, nx) sections at 25 m>
  long_offset_record.py diving <the same dir>
  long_offset_record.py data <observed dir with shot-NNN/{vx,vz,time}.npy>
  long_offset_record.py test

e.g. examples/marmousi2/25m and out/marmousi2/long-offset-observed (`just marmousi2`, then the
observed traces as examples/marmousi2/long-offset-true.toml says).

eikonal: first-arrival times from each of the survey's nine shots (x = 500..16500 m every
2 km, z = 50 m) to its receivers (z = 475 m, x = 500..16500 m every 25 m), by first-order
fast sweeping (Zhao 2005) with exact times within 8 nodes of the source, for P (1/vp
everywhere) and for S (1/vs in rock, 1/vp in water, where vs = 0): the earliest wave that
is S wherever it is in rock (on Marmousi2 the water wave, converted to S under the
receiver). Times are from the source's origin, not its wavelet's peak.
diving: the diving S wave alone, the water closed to it: it starts on the first solid node
under each shot at the time of the vertical water path, then travels as S in the rock.
data: per shot and offset bin, how loud the observed traces still are at the record's end.
"""
import array, ast, math, struct, sys
from pathlib import Path

H = 25.0
SHOTS = [500.0 + 2000.0 * k for k in range(9)]
SRC_Z = 50.0
REC_Z = 475.0
RECS = [500.0 + 25.0 * k for k in range(641)]


def read_npy(path):
    b = Path(path).read_bytes()
    assert b[:6] == b"\x93NUMPY", path
    major = b[6]
    if major == 1:
        (n,) = struct.unpack("<H", b[8:10])
        start = 10
    else:
        (n,) = struct.unpack("<I", b[8:12])
        start = 12
    header = ast.literal_eval(b[start:start + n].decode("latin1"))
    assert header["descr"] == "<f4" and not header["fortran_order"], header
    a = array.array("f")
    a.frombytes(b[start + n:])
    if sys.byteorder != "little":
        a.byteswap()
    return header["shape"], a


def eikonal(slow, nz, nx, si, sj, h=H, init=8):
    """First-order fast sweeping; slow[i*nx + j] in s/m."""
    INF = float("inf")
    t = [INF] * (nz * nx)
    s0 = slow[si * nx + sj]
    for i in range(max(0, si - init), min(nz, si + init + 1)):
        for j in range(max(0, sj - init), min(nx, sj + init + 1)):
            d = math.hypot(i - si, j - sj)
            if d <= init:
                t[i * nx + j] = d * h * s0
    orders = [
        (range(nz), range(nx)),
        (range(nz), range(nx - 1, -1, -1)),
        (range(nz - 1, -1, -1), range(nx)),
        (range(nz - 1, -1, -1), range(nx - 1, -1, -1)),
    ]
    for sweep in range(100):
        changed = 0.0
        for ri, rj in orders:
            for i in ri:
                row = i * nx
                up = row - nx if i > 0 else -1
                dn = row + nx if i < nz - 1 else -1
                for j in rj:
                    k = row + j
                    a = INF
                    if up >= 0:
                        a = t[up + j]
                    if dn >= 0:
                        v = t[dn + j]
                        if v < a:
                            a = v
                    b = t[k - 1] if j > 0 else INF
                    if j < nx - 1:
                        v = t[k + 1]
                        if v < b:
                            b = v
                    if a == INF and b == INF:
                        continue
                    f = slow[k] * h
                    if a > b:
                        a, b = b, a
                    if b - a >= f:
                        new = a + f
                    else:
                        new = 0.5 * (a + b + math.sqrt(2.0 * f * f - (b - a) ** 2))
                    old = t[k]
                    if new < old:
                        if old != INF and old - new > changed:
                            changed = old - new
                        elif old == INF:
                            changed = max(changed, 1.0)
                        t[k] = new
        if changed < 1e-7:
            break
    return t


def slownesses(vp, vs):
    sp = [1.0 / v for v in vp]
    ss = [1.0 / (s if s > 0 else p) for p, s in zip(vp, vs)]
    return sp, ss


def times_at_receivers(t, nx):
    ri = round(REC_Z / H)
    return [t[ri * nx + round(x / H)] for x in RECS]


def run_eikonal(d):
    (nz, nx), vp = read_npy(Path(d) / "vp.npy")
    _, vs = read_npy(Path(d) / "vs.npy")
    print(f"model {nz} x {nx} at {H} m: vp {min(vp):.0f}-{max(vp):.0f} m/s, "
          f"vs (rock) {min(v for v in vs if v > 0):.0f}-{max(vs):.0f} m/s, "
          f"water nodes {sum(1 for v in vs if v <= 0)}")
    ri = round(REC_Z / H)
    print(f"receiver row z = {ri * H:.0f} m: vs there {min(vs[ri*nx:(ri+1)*nx]):.0f}-"
          f"{max(vs[ri*nx:(ri+1)*nx]):.0f} m/s (0 = water)")
    sp, ss = slownesses(vp, vs)
    si = round(SRC_Z / H)
    offs = [1000.0 * k for k in range(1, 17)]
    allp, alls = [], []
    for xs in SHOTS:
        sj = round(xs / H)
        tp = times_at_receivers(eikonal(sp, nz, nx, si, sj), nx)
        ts = times_at_receivers(eikonal(ss, nz, nx, si, sj), nx)
        for x, a, b in zip(RECS, tp, ts):
            allp.append((abs(x - xs), x - xs, a))
            alls.append((abs(x - xs), x - xs, b))
        line = []
        for o in offs:
            for sign in (-1, 1):
                x = xs + sign * o
                if RECS[0] <= x <= RECS[-1]:
                    k = round((x - RECS[0]) / 25.0)
                    line.append(f"{sign*o/1000:+.0f}km P {tp[k]:.2f} S {ts[k]:.2f}")
        print(f"shot x = {xs:.0f}: " + "; ".join(line))
        sys.stdout.flush()
    print("\nby offset (all shots, both sides): P and S first-arrival time, min-max (s)")
    for o in offs:
        p = [t for a, _, t in allp if abs(a - o) < 1e-6]
        s = [t for a, _, t in alls if abs(a - o) < 1e-6]
        if p:
            print(f"  {o/1000:4.0f} km ({len(p)} pairs): P {min(p):.2f}-{max(p):.2f}, "
                  f"S {min(s):.2f}-{max(s):.2f}")
    pairs = len(allp)
    for f0, label in ((1.2, "1.2 Hz Ricker, peak at +1.00 s"), (0.6, "0.6 Hz Ricker, peak at +2.00 s")):
        t0 = 1.2 / f0
        half = 0.72 / f0  # side lobes to 5% of the peak
        print(f"\n{label}; whole wavelet (+-{half:.2f} s) inside 7 s needs t <= {7 - t0 - half:.2f} s, "
              f"its peak t <= {7 - t0:.2f} s")
        for name, rows in (("P", allp), ("S", alls)):
            whole = [a for a, _, t in rows if t <= 7 - t0 - half]
            peak = [a for a, _, t in rows if t <= 7 - t0]
            far_whole = max((a for a, _, t in rows if t <= 7 - t0 - half), default=0)
            near_cut = min((a for a, _, t in rows if t > 7 - t0 - half), default=float("nan"))
            print(f"  {name}: whole in {len(whole)}/{pairs} pairs, peak in {len(peak)}/{pairs}; "
                  f"cut from {near_cut/1000:.2f} km offset, whole to {far_whole/1000:.2f} km")
    w = [t for a, d, t in allp if abs(a - 16000) < 1e-6]
    s = [t for a, d, t in alls if abs(a - 16000) < 1e-6]
    print(f"\nend to end (16 km): P {w}, S {s}")


BLOCK = 1e3  # s/m: closed


def run_diving(d):
    (nz, nx), vp = read_npy(Path(d) / "vp.npy")
    _, vs = read_npy(Path(d) / "vs.npy")
    ss = [1.0 / s if s > 0 else BLOCK for s in vs]
    rows = []
    for xs in SHOTS:
        sj = round(xs / H)
        top = next(i for i in range(nz) if vs[i * nx + sj] > 0)
        t_water = sum(H / vp[i * nx + sj] for i in range(round(SRC_Z / H), top))
        # start: the solid node under the shot, then sweep with that node fixed
        t = eikonal(ss, nz, nx, top, sj, init=0)
        t = [v + t_water for v in t]
        tr = times_at_receivers(t, nx)
        line = []
        for k, x in enumerate(RECS):
            rows.append((abs(x - xs), tr[k]))
        for o in range(2000, 17000, 2000):
            for sign in (-1, 1):
                x = xs + sign * o
                if RECS[0] <= x <= RECS[-1]:
                    k = round((x - RECS[0]) / 25.0)
                    line.append(f"{sign*o/1000:+.0f}km {tr[k]:.2f}")
        print(f"shot x = {xs:.0f} (seafloor row {top}, water {t_water:.3f} s): " + "; ".join(line))
        sys.stdout.flush()
    print("\nby offset: diving S time min-max (s)")
    for o in range(1000, 17000, 1000):
        s = [t for a, t in rows if abs(a - o) < 1e-6]
        if s:
            print(f"  {o/1000:4.0f} km ({len(s)} pairs): {min(s):.2f}-{max(s):.2f}")
    for f0 in (1.2, 0.6):
        t0, half = 1.2 / f0, 0.72 / f0
        whole = [a for a, t in rows if t <= 7 - t0 - half]
        cut = min((a for a, t in rows if t > 7 - t0 - half), default=float("nan"))
        print(f"{f0} Hz: whole wavelet in {len(whole)}/{len(rows)} pairs; first cut at "
              f"{cut/1000:.2f} km offset; whole to {max(whole, default=0)/1000:.2f} km")
    far = max(t for a, t in rows)
    print(f"longest diving-S time to any receiver: {far:.2f} s")



def run_data(d):
    d = Path(d)
    shots = sorted(p for p in d.iterdir() if p.name.startswith("shot-"))
    print(f"{len(shots)} shots in {d}")
    bins = [(2000.0 * k, 2000.0 * (k + 1)) for k in range(8)]
    tot = {b: [0.0, 0.0, 0.0, 0, 0] for b in bins}
    for n, shot in enumerate(shots):
        (ns,), time = read_npy(shot / "time.npy")
        dt = time[1] - time[0]
        last = [i for i, t in enumerate(time) if t >= time[-1] - 0.5]
        last_q = [i for i, t in enumerate(time) if t >= time[-1] - 0.25]
        xs = SHOTS[n] if len(shots) == 9 else None
        for c in ("vx", "vz"):
            (nr, ns2), a = read_npy(shot / f"{c}.npy")
            assert ns2 == ns and nr == len(RECS)
            for r in range(nr):
                tr = a[r * ns:(r + 1) * ns]
                e = sum(v * v for v in tr)
                if e == 0:
                    continue
                el = sum(v * v for v in tr[last[0]:])
                peak = max(abs(v) for v in tr)
                pl = max(abs(v) for v in tr[last_q[0]:])
                off = abs(RECS[r] - xs)
                for b in bins:
                    if b[0] <= off < b[1] or (off == 16000.0 and b[1] == 16000.0):
                        tot[b][0] += el
                        tot[b][1] += e
                        tot[b][2] = max(tot[b][2], pl / peak)
                        tot[b][3] += 1
                        tot[b][4] += pl > 0.1 * peak
        print(f"  {shot.name}: {ns} samples, {time[0]:.3f}-{time[-1]:.3f} s (dt {dt:.4f})")
        sys.stdout.flush()
    print("offset bin: energy in the last 0.5 s / whole trace (vx+vz summed), "
          "largest |v| in the last 0.25 s / that trace's peak (max over the bin)")
    for b in bins:
        el, e, pl, n, loud = tot[b]
        if n:
            print(f"  {b[0]/1000:4.0f}-{b[1]/1000:2.0f} km ({n} traces): {el/e:.2e}, max {pl:.2f}, "
                  f"{loud} traces above 10% of their peak in the last 0.25 s")


def test():
    # homogeneous: t = r / v
    nz, nx = 141, 681
    sp = [1.0 / 2000.0] * (nz * nx)
    t = eikonal(sp, nz, nx, 2, 20)
    worst = 0.0
    for i, j in ((19, 660), (140, 680), (140, 20), (19, 100), (100, 400)):
        exact = math.hypot(i - 2, j - 20) * H / 2000.0
        worst = max(worst, abs(t[i * nx + j] - exact) / exact)
    print(f"homogeneous: worst relative error {worst:.4f}")
    # two layers: 2000 over 4000 m/s from 1000 m; head wave at the surface
    sp = [1.0 / (2000.0 if i * H < 1000.0 else 4000.0) for i in range(nz) for _ in range(nx)]
    t = eikonal(sp, nz, nx, 2, 20)
    worst = 0.0
    for j in (200, 400, 660):
        x = (j - 20) * H
        zs, zr = 1000.0 - 50.0, 1000.0 - 475.0
        ic = math.asin(0.5)
        head = x / 4000.0 + (zs + zr) * math.cos(ic) / 2000.0
        direct = math.hypot(x, 425.0) / 2000.0
        exact = min(head, direct)
        got = t[19 * nx + j]
        worst = max(worst, abs(got - exact) / exact)
        print(f"  x {x:.0f}: {got:.4f} vs {exact:.4f}")
    print(f"two layers: worst relative error {worst:.4f}")


if __name__ == "__main__":
    {"eikonal": lambda: run_eikonal(sys.argv[2]), "diving": lambda: run_diving(sys.argv[2]),
     "data": lambda: run_data(sys.argv[2]), "test": test}[sys.argv[1]]()
