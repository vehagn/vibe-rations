"""The first stage's windows for elastic-shift.toml: for each OBS, a few lines t = |offset| /
velocity + delay after the first arrivals of the observed traces and of the start's, so that
the time shifts compare first arrivals and little else.

    python3 -I windows.py OBSERVED START CONFIG OUT

OBSERVED and START are `run --shots` directories (shot-NNN/p.npy and time.npy) of
elastic-true.toml and of CONFIG's start; CONFIG is elastic-shift.toml, whose line MARKER this
replaces with one `[[inversion.stage.mute]]` a line; OUT is the configuration to run, written
beside CONFIG, since its model files are relative to it. Prints each OBS's lines, how far its
window runs past the onsets, and the start's lags against the observed traces in the window
(numpy; tomllib, Python 3.11 or later).

A trace's onset is where the envelope of its pressure first reaches FRACTION of its largest, or
MARGIN times its level in the first QUIET seconds, whichever is higher (the traces are free of
noise: what comes before the first arrival is the scheme's precursors and the time-dispersion
transform's spread). An onset more than LATER after the median of the points midway between its
neighbours 1, 2 and 3 receivers either side is left out: only a late onset can lengthen a
window, and no first arrival bends that far between receivers 200 m apart. The window must hold
the first arrival of both traces whole, so each trace's line lies at least AFTER past the later
of its two onsets: a Ricker's envelope reaches 1e-3 of its peak 2.63 / (pi f0) before it, 1.05
s at 0.8 Hz, and its main lobe ends about 0.6 s after. The lines are those of the upper concave
hull of those times against |offset|, both sides of the OBS together: every such line lies
above all of them, and so does the least of several. Of the hull's lines, at most LINES are
kept, those that leave the window least past the hull at its worst.
"""
import glob
import itertools
import os
import sys
import tomllib

import numpy as np

FRACTION = 1e-3
MARGIN = 30.0
QUIET = 0.5  # s: the shallowest seabed lies 1.9 km down, 1.26 s from the surface in water
LATER = 0.5  # s
AFTER = 2.0  # s
TAPER = 1.25  # s, a period of the 0.8 Hz Ricker
LINES = 4
CANDIDATES = 24
FLAT = 1.0 / 50000.0  # s/m: a line flatter than 50 km/s is written flat
MARKER = "# windows.py writes the first stage's mutes here"


def envelope(a):
    """|a + i H a| along the last axis, the trace padded with as many zeros, so that its loud
    end doesn't wrap round onto its quiet start."""
    n = a.shape[-1]
    m = 2 * n
    f = np.fft.rfft(a, m, axis=-1)
    h = np.full(f.shape[-1], 2.0)
    h[0] = 1.0
    h[-1] = 1.0
    spectrum = np.zeros(a.shape[:-1] + (m,), dtype=complex)
    spectrum[..., : f.shape[-1]] = f * h
    return np.abs(np.fft.ifft(spectrum, axis=-1)[..., :n])


def onsets(p, times):
    """Each trace's first arrival onset, s; NaN where none is found or it stands apart."""
    e = envelope(p)
    quiet = times < QUIET
    level = np.maximum(FRACTION * e.max(axis=1), MARGIN * e[:, quiet].max(axis=1))
    above = (e >= level[:, None]) & (e.max(axis=1) > 0.0)[:, None]
    first = np.where(above.any(axis=1), above.argmax(axis=1), -1)
    t = np.where(first >= 0, times[np.clip(first, 0, None)], np.nan)
    kept = t.copy()
    for r in range(len(t)):
        # Midway between the neighbours k receivers either side, for k = 1, 2, 3.
        between = [0.5 * (t[r - k] + t[r + k]) for k in (1, 2, 3)
                   if r - k >= 0 and r + k < len(t) and np.isfinite(t[r - k] + t[r + k])]
        if between and t[r] - np.median(between) > LATER:
            kept[r] = np.nan
    return kept


def upper_hull(x, t):
    """The vertices of the upper concave hull of the points, by x."""
    order = np.lexsort((-t, x))
    hull = []
    for i in order:
        if hull and x[hull[-1]] == x[i]:
            continue
        while len(hull) >= 2:
            a, b = hull[-2], hull[-1]
            # b goes if it lies on or under the chord from a to i.
            if (t[b] - t[a]) * (x[i] - x[a]) <= (t[i] - t[a]) * (x[b] - x[a]):
                hull.pop()
            else:
                break
        hull.append(i)
    return np.array(hull)


def lines_for(x, t):
    """At most LINES lines (slope s/m, value at 0 s) whose least lies on or above every point,
    as little past the hull as can be, and how far past it they leave the window at worst."""
    h = upper_hull(x, t)
    hx, ht = x[h], t[h]
    if len(h) == 1:
        return [(0.0, ht[0])], 0.0
    slopes = np.diff(ht) / np.diff(hx)
    values = ht[:-1] - slopes * hx[:-1]
    # Lines falling with offset can't be written; the hull's highest point, flat, stands for
    # them all (the hull is concave, so nothing lies above its peak).
    rising = slopes > FLAT
    candidates = [(s, v) for s, v in zip(slopes[rising], values[rising])]
    # A smoothly bending branch puts every onset on the hull: CANDIDATES of its lines, spread
    # evenly along it, are enough to choose LINES from.
    if len(candidates) > CANDIDATES:
        keep = np.unique(np.round(np.linspace(0, len(candidates) - 1, CANDIDATES)).astype(int))
        candidates = [candidates[k] for k in keep]
    if not rising.all():
        candidates.append((0.0, ht.max()))
    best = None
    for k in range(1, min(LINES, len(candidates)) + 1):
        for chosen in itertools.combinations(candidates, k):
            w = np.min([s * hx + v for s, v in chosen], axis=0)
            excess = np.max(w - ht)
            if best is None or excess < best[1] - 1e-9:
                best = (list(chosen), excess)
    return best


def receivers(cfg):
    """The receivers' x, in the order a run records them."""
    rec = cfg["receivers"]
    if rec.get("point"):
        sys.exit("receiver points aren't handled: lines only")
    return np.concatenate(
        [np.linspace(line["from"][0], line["to"][0], line["count"]) for line in rec["line"]]
    )


def shots(directory, n):
    found = sorted(glob.glob(os.path.join(directory, "shot-*")))
    if len(found) != n:
        sys.exit(f"{len(found)} shots in {directory}, {n} sources in the configuration")
    return found


def lag(s, d, times, w, reach):
    """The lag of s against d (positive: s late) where their correlation peaks within
    `reach` seconds, both multiplied by the window w."""
    n = len(times)
    dt = times[1] - times[0]
    m = 1 << int(np.ceil(np.log2(2 * n)))
    c = np.fft.irfft(np.fft.rfft(s * w, m) * np.conj(np.fft.rfft(d * w, m)), m)
    k = int(round(reach / dt))
    lags = np.concatenate([c[-k:], c[: k + 1]])
    if lags.max() <= 0.0:
        return np.nan
    return (np.argmax(lags) - k) * dt


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    observed, start, config, out = sys.argv[1:]
    text = open(config).read()
    if text.count(MARKER + "\n") != 1:
        sys.exit(f"{config} must hold the line {MARKER!r} once")
    if os.path.dirname(os.path.abspath(out)) != os.path.dirname(os.path.abspath(config)):
        sys.exit("OUT must lie beside CONFIG, as its model files are relative to it")
    cfg = tomllib.loads(text)
    max_shift = cfg["inversion"]["max_shift"]
    xs = [s["position"][0] for s in cfg["source"]]
    rx = receivers(cfg)
    observed_shots = shots(observed, len(xs))
    start_shots = shots(start, len(xs))

    tables, lags = [], []
    print(f"{'OBS':>3} {'x (km)':>7} {'traces':>6} {'lines (km/s at s)':<56} "
          f"{'past the onsets, s: median':>26} {'90%':>5} {'worst':>6}")
    for i, (sx, od, sd) in enumerate(zip(xs, observed_shots, start_shots)):
        times = np.load(os.path.join(od, "time.npy")).astype(np.float64)
        if not np.array_equal(times, np.load(os.path.join(sd, "time.npy")).astype(np.float64)):
            sys.exit(f"{od} and {sd} are sampled differently")
        d = np.load(os.path.join(od, "p.npy")).astype(np.float64)
        s = np.load(os.path.join(sd, "p.npy")).astype(np.float64)
        if d.shape != (len(rx), len(times)) or s.shape != d.shape:
            sys.exit(f"{od}: traces of shape {d.shape} and {s.shape}, not {(len(rx), len(times))}")
        later = np.fmax(onsets(d, times), onsets(s, times))  # NaN only where both are
        ok = np.isfinite(later)
        offset = np.abs(rx - sx)
        if ok.sum() < 2:
            sys.exit(f"OBS {i}: {ok.sum()} onsets found")
        chosen, _ = lines_for(offset[ok], later[ok] + AFTER)
        window = np.min([sl * offset + v for sl, v in chosen], axis=0)
        past = window[ok] - later[ok]
        words = ", ".join(f"{1e-3 / sl:.2f} at {v:.2f}" if sl > 0.0 else f"flat at {v:.2f}"
                          for sl, v in chosen)
        print(f"{i:>3} {sx / 1e3:>7.1f} {ok.sum():>6} {words:<56} {np.median(past):>26.2f} "
              f"{np.percentile(past, 90):>5.2f} {past.max():>6.2f}")
        for sl, v in chosen:
            table = ["[[inversion.stage.mute]]", f"shot = {i}", 'keep = "before"']
            if sl > 0.0:
                table.append(f"velocity = {1.0 / sl:.1f}")
            table += [f"delay = {v:.3f}", f"taper = {TAPER}"]
            tables.append("\n".join(table))
        # The weight the mutes give each sample, as the misfit takes them.
        for r in np.flatnonzero(ok):
            line = window[r]
            w = np.where(times <= line, 1.0,
                         np.where(times >= line + TAPER, 0.0,
                                  0.5 * (1.0 + np.cos(np.pi * (times - line) / TAPER))))
            lags.append((offset[r], lag(s[r], d[r], times, w, 2.0)))

    lags = np.array(lags)
    x, l = lags[:, 0], lags[:, 1]
    print(f"\nthe start's lag against the observed traces in the window (positive: late), "
          f"max_shift {max_shift} s, half a period {TAPER / 2} s")
    print(f"{'offset (km)':>12} {'traces':>7} {'median':>7} {'|lag| 90%':>9} "
          f"{'> half a period':>15} {'> max_shift':>11}")
    edges = [0, 10, 20, 40, 80, 120, 200]
    for lo, hi in zip(edges[:-1], edges[1:]):
        m = (x >= lo * 1e3) & (x < hi * 1e3) & np.isfinite(l)
        if m.any():
            a = np.abs(l[m])
            print(f"{lo:>5}-{hi:<6} {m.sum():>7} {np.median(l[m]):>7.2f} "
                  f"{np.percentile(a, 90):>9.2f} {(a > TAPER / 2).mean():>15.1%} "
                  f"{(a > max_shift).mean():>11.1%}")
    a = np.abs(l[np.isfinite(l)])
    print(f"{'all':>12} {len(a):>7} {np.median(l[np.isfinite(l)]):>7.2f} "
          f"{np.percentile(a, 90):>9.2f} {(a > TAPER / 2).mean():>15.1%} "
          f"{(a > max_shift).mean():>11.1%}")

    written = text.replace(MARKER + "\n", f"# written by windows.py from {observed} and {start}\n"
                           + "\n".join(tables) + "\n")
    with open(out, "w") as f:
        f.write(written)
    print(f"\n{len(tables)} mutes for {len(xs)} OBS into {out}")


if __name__ == "__main__":
    main()
