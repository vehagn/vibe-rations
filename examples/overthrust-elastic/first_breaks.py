"""Where each stage's time damping should begin: the first breaks of the observed traces
(`run --shots` of true.toml), and the straight line t = |offset| / V + D that best stands for
them, for make_configs.py --line V D. Usage: python3 first_breaks.py
out/overthrust-elastic/observed [true.toml] [--onsets] (numpy; tomllib, Python 3.11 or later).
With --onsets it also writes each shot's picks into its directory as onset.npy (float32 s, one
a receiver, a pick left out filled in linearly from its shot's neighbours), where a mute with
`onsets = true` begins: make_configs.py --onsets damps from them, as the paper did.

A receiver's first break is where the envelope of vx and vz together first reaches FRACTION of
its largest, or MARGIN times its level in the first QUIET seconds, whichever is higher (the
traces are free of noise; what precedes the arrivals is the scheme's precursors and the
time-dispersion transform's spread). Picks more than FROM_MEDIAN from the median of the 15
receivers around are left out.

Brossier et al. damp each trace from its own first-arrival time; a mute damps every trace from
one line. A line before a first break damps that arrival itself, by exp(-gap / tau), which is
what the damping must not do to the long offsets it is meant to keep; a line after one leaves
the first arrival undamped and a little of what follows, which costs less. So the line is the
one whose largest gap before any pick is least, among the lines no later than LATE after every
pick (about the 4 Hz Ricker's main lobe, from its onset past its peak). Prints the line, the
gaps by offset, and what the strongest damping (tau = 0.67 s) leaves of the first arrival at
the worst gap.
"""
import glob
import os
import sys
import tomllib

import numpy as np

FRACTION = 1e-3
MARGIN = 30.0
QUIET = 0.04  # s: no wave reaches a receiver this early (the wavelet's onset is near 0.05 s)
FROM_MEDIAN = 0.1  # s
LATE = 0.25  # s
TAU = 1.0 / 1.5  # s, the strongest damping's time constant
here = os.path.dirname(os.path.abspath(__file__))


def envelope(a):
    """|a + i H a| along the last axis."""
    n = a.shape[-1]
    f = np.fft.fft(a, axis=-1)
    h = np.zeros(n)
    h[0] = 1.0
    h[1:(n + 1) // 2] = 2.0
    if n % 2 == 0:
        h[n // 2] = 1.0
    return np.abs(np.fft.ifft(f * h, axis=-1))


def picks(directory, times):
    vx = np.load(os.path.join(directory, "vx.npy")).astype(np.float64)
    vz = np.load(os.path.join(directory, "vz.npy")).astype(np.float64)
    e = np.sqrt(envelope(vx) ** 2 + envelope(vz) ** 2)
    quiet = times < QUIET
    level = np.maximum(FRACTION * e.max(axis=1), MARGIN * e[:, quiet].max(axis=1))
    above = e >= level[:, None]
    first = np.where(above.any(axis=1), above.argmax(axis=1), -1)
    t = np.where(first >= 0, times[np.clip(first, 0, None)], np.nan)
    kept = t.copy()
    for r in range(len(t)):
        around = t[max(r - 7, 0):r + 8]
        around = around[np.isfinite(around)]
        if not np.isfinite(t[r]) or abs(t[r] - np.median(around)) >= FROM_MEDIAN:
            kept[r] = np.nan
    return kept


write_onsets = "--onsets" in sys.argv
args = [a for a in sys.argv[1:] if a != "--onsets"]
observed = args[0]
cfg = tomllib.load(open(args[1] if len(args) > 1 else os.path.join(here, "true.toml"), "rb"))
xs = [s["position"][0] for s in cfg["source"]]
line = cfg["receivers"]["line"][0]
receivers = np.linspace(line["from"][0], line["to"][0], line["count"])
offsets, times_all, shot_picks = [], [], []
shots = sorted(glob.glob(os.path.join(observed, "shot-*")))
if len(shots) != len(xs):
    sys.exit(f"{len(shots)} shots in {observed}, {len(xs)} sources in the configuration")
for s, d in enumerate(shots):
    times = np.load(os.path.join(d, "time.npy")).astype(np.float64)
    t = picks(d, times)
    ok = np.isfinite(t)
    offsets.append(np.abs(receivers - xs[s])[ok])
    times_all.append(t[ok])
    shot_picks.append(t)
x = np.concatenate(offsets)
t = np.concatenate(times_all)
total = len(xs) * len(receivers)
print(f"{len(t)} picks of {total} kept ({total - len(t)} left out)")

best = None
for v in np.arange(1500.0, 8000.0, 10.0):
    d = np.min(t + LATE - x / v)  # the latest line no more than LATE after any pick
    worst = np.max(t - (x / v + d))
    if best is None or worst < best[2]:
        best = (v, d, worst)
v, d, worst = best
gap = t - (x / v + d)
print(f"line: velocity {v:.0f} m/s, delay {d:.3f} s; largest gap before a pick {worst:.3f} s, "
      f"where tau = {TAU:.2f} s leaves exp(-gap / tau) = {np.exp(-worst / TAU):.2f} of the arrival")
print(f"{'offset (km)':>12} {'picks':>6} {'median gap':>11} {'largest':>8} {'smallest':>9} "
      f"{'pick (s)':>9}")
for lo in range(0, 20, 2):
    m = (x >= lo * 1000.0) & (x < (lo + 2) * 1000.0)
    if m.any():
        print(f"{lo:>5}-{lo + 2:<6} {m.sum():>6} {np.median(gap[m]):>11.3f} {gap[m].max():>8.3f} "
              f"{gap[m].min():>9.3f} {np.median(t[m]):>9.3f}")
print(f"python3 make_configs.py --line {v:.0f} {d:.3f}")
if write_onsets:
    # A pick left out takes the line plus its neighbours' gap from it, interpolated along the
    # receivers (beyond the last pick, that pick's gap).
    for s, directory in enumerate(shots):
        t_s = shot_picks[s]
        ok = np.isfinite(t_s)
        line_s = np.abs(receivers - xs[s]) / v + d
        gap_s = np.interp(receivers, receivers[ok], (t_s - line_s)[ok])
        onsets = np.where(ok, t_s, line_s + gap_s).astype(np.float32)
        np.save(os.path.join(directory, "onset.npy"), onsets)
    print(f"wrote onset.npy in each of the {len(shots)} shots, the {total - len(t)} picks left out "
          "filled in from their neighbours' gaps from the line")
