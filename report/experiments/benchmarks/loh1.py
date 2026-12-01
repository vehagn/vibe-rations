#!/usr/bin/env python3
"""LOH.1 (examples/loh1.toml) against its frequency–wavenumber reference solution, on several
grids and with the settings changed one at a time.

    python3 report/experiments/benchmarks/loh1.py run <raw> <variant>
    python3 report/experiments/benchmarks/loh1.py reduce <raw> <data> <variant>...

`run` writes the variant's configuration into <raw> from the example, runs it there with
`vibe-rations run` and notes how long that took. `reduce` compares the velocity at the station
10 km from the epicentre with the reference (examples/loh1/fetch.sh fetches it), as the
L2 misfit and as the envelope and phase misfits of Kristeková et al. (2006), and writes the
tables, curves and values the report shows, with pictures of the surface's vertical velocity
from the run at 50 m.
"""

import cmath
import json
import math
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
EXAMPLE = ROOT / "examples/loh1.toml"
REFERENCE = ROOT / "data/loh1/LOH.1_prose3"

# The source's moment rate: a Gaussian of this spread (s), centred six spreads after the
# start. SW4 runs the test with 0.06; the test's organisers compared at 0.05.
SPREAD = 0.06
# The test compares this many seconds.
WINDOW = 9.0
# The band of the envelope and phase misfits, and how many frequencies sample it.
BAND = (0.25, 5.0)
FREQUENCIES = 40
# The Morlet wavelet's frequency, as Kristeková et al. take it.
OMEGA0 = 6.0
# The times (s) of the pictures of the free surface's vertical velocity, from the run that
# keeps it (`surface` below), and the run's snapshot of that plane, kept every second.
PICTURES = {"a": 2.0, "b": 4.0, "c": 6.0}
SURFACE = """[[snapshot]]
field = "vz"
plane = "xy"
at = 0.0
interval = 1.0
formats = ["npy"]

"""

# What each variant changes in the example: the spacing (m), and optionally the distance from
# the source and the last station to the box's sides (`margin`, 3 km in the example) with
# the box's depth, the side layers' plain damping, the slope-continued mirror at the free
# surface, the model's sampling at the interface, the scheme, the source's spread, and the
# record's length (s).
VARIANTS = {
    "h100": {"spacing": 100.0, "label": "100 m"},
    "h67": {"spacing": 200.0 / 3.0, "label": "66.7 m"},
    "h50": {"spacing": 50.0, "label": "50 m (the example)", "surface": True},
    "h33": {"spacing": 100.0 / 3.0, "label": "33.3 m"},
    "h25": {"spacing": 25.0, "label": "25 m"},
    "wide100": {
        "spacing": 100.0,
        "margin": 15000.0,
        "depth": 17000.0,
        "label": "100 m: sides 15 km away",
    },
    "short100": {"spacing": 100.0, "duration": 9.0, "label": "100 m: record of 9 s"},
    "sponge100": {"spacing": 100.0, "sponge": 0.2, "label": "100 m: plain damping 0.2"},
    "sponge50": {"spacing": 50.0, "sponge": 0.2, "label": "50 m: plain damping 0.2"},
    "slope50": {"spacing": 50.0, "slope": True, "label": "50 m: slope-continued mirror"},
    "nodes50": {
        "spacing": 50.0,
        "model": '[model]\ninterfaces = "nodes"\n\n',
        "label": "50 m: interface sampled at the nodes",
    },
    "narrow100": {"spacing": 100.0, "spread": 0.05, "label": "100 m: spread 0.05 s"},
    "narrow50": {"spacing": 50.0, "spread": 0.05, "label": "50 m: spread 0.05 s"},
    # As the finite-difference codes of the original exercise ran it.
    "order4": {
        "spacing": 100.0,
        "spread": 0.05,
        "scheme": 'order = 4\ncoefficients = "taylor"\nremove_time_dispersion = false\n',
        "label": "100 m: spread 0.05 s and order 4",
    },
}


def configuration(name: str) -> str:
    """The example with the variant's changes, each of which must find its line."""
    variant = VARIANTS[name]
    h = variant["spacing"]
    margin = variant.get("margin", 3000.0)
    depth = variant.get("depth", 5000.0)
    text = EXAMPLE.read_text()
    text = text[text.index("[grid]") :]

    def swap(pattern: str, line: str) -> None:
        nonlocal text
        text, found = re.subn(pattern, line, text, flags=re.MULTILINE)
        assert found == 1, f"{pattern}: {found} lines in {EXAMPLE}"

    points = [round(extent / h) + 1 for extent in (2 * margin + 6000, 2 * margin + 8000, depth)]
    swap(r"^points = .*$", f"points = {points}")
    swap(r"^spacing = .*$", f"spacing = {h!r}")
    swap(r"^position = .*$", f"position = [{margin}, {margin}, 2000.0]")
    swap(r"^from = .*$", f"from = [{margin + 600}, {margin + 800}, 0.0]")
    swap(r"^to = .*$", f"to = [{margin + 6000}, {margin + 8000}, 0.0]")
    slope = "\nsurface_slope = true" if variant.get("slope") else ""
    swap(r"^pml_sponge = .*$", f"pml_sponge = {variant.get('sponge', 0.0)}{slope}")
    if "duration" in variant:
        swap(r"^duration = .*$", f"duration = {variant['duration']}")
    if "spread" in variant:
        spread = variant["spread"]
        frequency = 1 / (math.pi * spread * math.sqrt(2))
        swap(
            r"^wavelet = .*$",
            f'wavelet = {{ kind = "gaussian", frequency = {frequency:.6f}, delay = {6 * spread} }}',
        )
    if "model" in variant:
        swap(r"^\[\[model\.layer\]\]\ntop = 0\.0$", variant["model"] + "[[model.layer]]\ntop = 0.0")
    if "scheme" in variant:
        text += "\n[scheme]\n" + variant["scheme"]
    # A snapshot only reads the wavefield, so the run's traces stay as they are.
    if variant.get("surface"):
        swap(r"^\[output\]$", SURFACE + "[output]")
    return f"# {name}: examples/loh1.toml as report/experiments/benchmarks/loh1.py changed it\n\n{text}"


def run(raw: Path, name: str) -> None:
    raw.mkdir(parents=True, exist_ok=True)
    config = raw / f"{name}.toml"
    config.write_text(configuration(name))
    command = ["vibe-rations", "run", str(config), "--out", str(raw / name), "--quiet"]
    print(" ".join(command), flush=True)
    start = time.monotonic()
    subprocess.run(command, cwd=ROOT, check=True)
    (raw / name / "seconds.txt").write_text(f"{time.monotonic() - start:.1f}\n")


def reference(spread: float) -> tuple[float, dict[str, list[float]]]:
    """The reference's sample interval and its radial, transverse and vertical velocity for
    a Gaussian moment rate of that spread, over the test's window."""
    if not REFERENCE.exists():
        sys.exit(f"{REFERENCE} is missing: run examples/loh1/fetch.sh")
    rows = [[float(x) for x in line.split()] for line in REFERENCE.read_text().splitlines()]
    dt = (rows[-1][0] - rows[0][0]) / (len(rows) - 1)
    # The file holds the response to a moment rate that is a spike, in the units and signs
    # SW4's tools/ReadUHS.m undoes; the vertical axis there points up.
    spike = {
        "r": [1e5 * row[2] for row in rows],
        "t": [1e5 * row[3] for row in rows],
        "v": [-1e5 * row[1] for row in rows],
    }
    # Convolved with the moment rate, which is negligible beyond 14 spreads after its start.
    reach = round(14 * spread / dt)
    gaussian = [
        dt * math.exp(-0.5 * ((k * dt - 6 * spread) / spread) ** 2) / (math.sqrt(2 * math.pi) * spread)
        for k in range(reach + 1)
    ]
    count = round(WINDOW / dt) + 1
    return dt, {
        key: [
            sum(gaussian[k] * series[i - k] for k in range(min(i, reach) + 1))
            for i in range(count)
        ]
        for key, series in spike.items()
    }


def station(directory: Path, dt: float, count: int) -> dict[str, list[float]]:
    """A run's velocity at the last station, turned to radial and transverse about the
    epicentre (the stations lie along (0.6, 0.8)) and interpolated to the reference's times."""
    (samples,), times = reportlib.load_npy(directory / "time.npy")
    first, interval = times[0], (times[-1] - times[0]) / (samples - 1)
    last = {}
    for component in ("vx", "vy", "vz"):
        (receivers, n), values = reportlib.load_npy(directory / f"{component}.npy")
        last[component] = values[(receivers - 1) * n : receivers * n]
    turned = {
        "r": [0.6 * x + 0.8 * y for x, y in zip(last["vx"], last["vy"])],
        "t": [-0.8 * x + 0.6 * y for x, y in zip(last["vx"], last["vy"])],
        "v": list(last["vz"]),
    }

    def cubic(series: list[float], t: float) -> float:
        x = (t - first) / interval
        i = min(max(math.floor(x), 1), samples - 3)
        u = x - i
        return (
            -u * (u - 1) * (u - 2) / 6 * series[i - 1]
            + (u + 1) * (u - 1) * (u - 2) / 2 * series[i]
            - (u + 1) * u * (u - 2) / 2 * series[i + 1]
            + (u + 1) * u * (u - 1) / 6 * series[i + 2]
        )

    return {key: [cubic(series, i * dt) for i in range(count)] for key, series in turned.items()}


def l2(a: list[float], b: list[float]) -> float:
    """The root of the summed squares of a - b over that of b."""
    return math.sqrt(sum((x - y) ** 2 for x, y in zip(a, b)) / sum(y * y for y in b))


class Wavelets:
    """Morlet wavelet transforms of series of one length, discretised as ObsPy's
    `obspy.signal.tf_misfit.cwt` does (Krischer et al. 2015), so the misfits below are its
    `em` and `pm` with `norm="global"`: checked against it, the same to 0.01%."""

    def __init__(self, count: int, dt: float):
        self.count, self.dt = count, dt
        doubled = 2 * count
        self.size = 2 * 2 ** math.ceil(math.log2(doubled))
        self.twiddles = {}
        size = self.size
        while size > 1:
            self.twiddles[size] = [cmath.exp(-2j * math.pi * k / size) for k in range(size // 2)]
            size //= 2
        lo, hi = (math.log10(f) for f in BAND)
        frequencies = [10 ** (lo + n * (hi - lo) / (FREQUENCIES - 1)) for n in range(FREQUENCIES)]
        # The wavelets, reversed and centred in a window twice the series' length.
        middle = (doubled - 1) * dt / 2
        self.start = int(middle / dt)
        self.wavelets = []
        for f in frequencies:
            a = OMEGA0 / (2 * math.pi * f)
            samples = []
            for j in range(doubled):
                x = -(j * dt - middle) / a
                psi = math.pi**-0.25 * cmath.exp(1j * OMEGA0 * x) * math.exp(-x * x / 2)
                samples.append(psi.conjugate() / math.sqrt(a))
            self.wavelets.append(self.fft(samples + [0j] * (self.size - doubled)))

    def fft(self, x: list[complex]) -> list[complex]:
        n = len(x)
        if n == 1:
            return x
        even, odd = self.fft(x[0::2]), self.fft(x[1::2])
        turned = [w * o for w, o in zip(self.twiddles[n], odd)]
        return [e + t for e, t in zip(even, turned)] + [e - t for e, t in zip(even, turned)]

    def transform(self, series: list[float]) -> list[list[complex]]:
        """The transform at every frequency and time (unnormalised: only ratios are used)."""
        spectrum = self.fft([complex(s) for s in series] + [0j] * (self.size - self.count))
        rows = []
        for wavelet in self.wavelets:
            product = [(w * s).conjugate() for w, s in zip(wavelet, spectrum)]
            inverse = self.fft(product)
            rows.append([z.conjugate() for z in inverse[self.start : self.start + self.count]])
        return rows


def envelope_and_phase(w: list[list[complex]], w_ref: list[list[complex]]) -> tuple[float, float]:
    """The single-valued envelope and phase misfits of Kristeková et al. (2006), with the
    reference's transform as the weight and the norm."""
    envelope = phase = norm = 0.0
    for row, row_ref in zip(w, w_ref):
        for z, z_ref in zip(row, row_ref):
            modulus = abs(z_ref)
            envelope += (abs(z) - modulus) ** 2
            phase += (modulus * cmath.phase(z * z_ref.conjugate()) / math.pi) ** 2
            norm += modulus**2
    return math.sqrt(envelope / norm), math.sqrt(phase / norm)


def reduce(raw: Path, data: Path, names: list[str]) -> None:
    data.mkdir(parents=True, exist_ok=True)
    parts = ("r", "t", "v")
    # The reference and its transforms, for each spread of the source the variants use.
    spreads = {name: VARIANTS[name].get("spread", SPREAD) for name in names}
    references = {spread: reference(spread) for spread in set(spreads.values())}
    dt, exact = references[SPREAD]
    count = len(exact["r"])
    wavelets = Wavelets(count, dt)
    transforms = {
        spread: {key: wavelets.transform(series) for key, series in curves.items()}
        for spread, (_, curves) in references.items()
    }

    traces, rows, values = {}, [], {}
    for name in names:
        facts = json.loads((raw / name / "run.json").read_text())
        traces[name] = station(raw / name, dt, count)
        row = {
            "run": name,
            "label": VARIANTS[name]["label"],
            "h": facts["spacing"][0],
            "ppw": facts["points_per_wavelength"],
            "mcells": math.prod(facts["points"]) / 1e6,
            "steps": facts["steps"],
            "gib": facts["memory_bytes"] / 2**30,
            "seconds": float((raw / name / "seconds.txt").read_text()),
        }
        for key in parts:
            em, pm = envelope_and_phase(
                wavelets.transform(traces[name][key]), transforms[spreads[name]][key]
            )
            row[f"l2_{key}"] = 100 * l2(traces[name][key], references[spreads[name]][1][key])
            row[f"em_{key}"] = 100 * em
            row[f"pm_{key}"] = 100 * pm
        for measure in ("l2", "em", "pm"):
            row[f"{measure}_mean"] = sum(row[f"{measure}_{key}"] for key in parts) / 3
        rows.append(row)
        for column, value in row.items():
            if column not in ("run", "label"):
                values[f"{name}_{column}"] = value
        print(name, {k: round(v, 2) for k, v in row.items() if k[:3] in ("l2_", "em_", "pm_")}, flush=True)

    header = list(rows[0])
    grids = [row for row in rows if re.fullmatch(r"h\d+", row["run"])]
    others = [row for row in rows if row not in grids]
    reportlib.write_csv(data / "grids.csv", header, ([row[c] for c in header] for row in grids))
    if others:
        reportlib.write_csv(data / "variants.csv", header, ([row[c] for c in header] for row in others))

    # How far each run at 100 m is from the one in the box the test describes: the boundaries'
    # part of the misfit.
    if "wide100" in traces:
        for name in ("h100", "sponge100"):
            if name in traces:
                for key in parts:
                    values[f"{name}_from_wide_{key}"] = 100 * l2(traces[name][key], traces["wide100"][key])

    # What ending the record at the window's end costs: the same run with 9 and with 10 s,
    # as the misfit between the two and as their largest difference over the longer one's
    # peak.
    if "short100" in traces and "h100" in traces:
        for key in parts:
            short, long = traces["short100"][key], traces["h100"][key]
            values[f"short100_from_h100_{key}"] = 100 * l2(short, long)
            values[f"short100_end_{key}"] = (
                100 * max(abs(a - b) for a, b in zip(short, long)) / max(abs(b) for b in long)
            )

    # The curves: the reference and every run with the example's source, at every other
    # sample of the reference.
    keep = range(0, count, 2)
    header = ["t"] + [f"exact_{key}" for key in parts]
    columns = [[i * dt for i in range(count)]] + [exact[key] for key in parts]
    for name in names:
        if spreads[name] != SPREAD:
            continue
        for key in parts:
            header.append(f"{name}_{key}")
            columns.append(traces[name][key])
    reportlib.write_csv(data / "traces.csv", header, ([c[i] for c in columns] for i in keep))

    values.update(
        {
            "spread": SPREAD,
            "window": WINDOW,
            "band_low": BAND[0],
            "band_high": BAND[1],
            "frequencies": FREQUENCIES,
            "reference_interval_ms": dt * 1e3,
            "peak_r": max(abs(x) for x in exact["r"]),
            "peak_t": max(abs(x) for x in exact["t"]),
            "peak_v": max(abs(x) for x in exact["v"]),
        }
    )
    for name in names:
        if VARIANTS[name].get("surface"):
            values.update(pictures(raw / name, data))
    reportlib.write_values(data, values)


def pictures(directory: Path, data: Path) -> dict[str, float]:
    """The free surface's vertical velocity at the times of PICTURES, without the absorbing
    layers and with y up, each in the diverging colour map scaled to its own largest value;
    and the values a figure needs to place them, with the picture's edges in km."""
    facts = json.loads((directory / "run.json").read_text())
    dt, h, layer = facts["dt"], facts["spacing"][0], facts["pml_width"]
    nx, ny, _ = facts["points"]
    stills = sorted((directory / "snapshots").glob("vz_xy0_*.npy"))
    values = {
        "surface_x0_km": layer * h / 1000,
        "surface_x1_km": (nx - 1 - layer) * h / 1000,
        "surface_y0_km": layer * h / 1000,
        "surface_y1_km": (ny - 1 - layer) * h / 1000,
    }
    for label, seconds in PICTURES.items():
        best = min(stills, key=lambda p: abs(int(p.stem.rsplit("_", 1)[1]) * dt - seconds))
        shape, field = reportlib.load_npy(best)
        assert list(shape) == [ny, nx], f"{best}: shape {shape}"
        rows = [
            [field[j * nx + i] for i in range(layer, nx - layer)]
            for j in range(ny - 1 - layer, layer - 1, -1)
        ]
        peak = max(abs(x) for row in rows for x in row)
        reportlib.write_png(data / f"surface_{label}.png", rows, -peak, peak, "diverging")
        values[f"surface_{label}_time"] = int(best.stem.rsplit("_", 1)[1]) * dt
        values[f"surface_{label}_peak"] = peak
    return values


if __name__ == "__main__":
    if sys.argv[1] == "run":
        run(Path(sys.argv[2]), sys.argv[3])
    elif sys.argv[1] == "reduce":
        reduce(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4:])
    else:
        sys.exit(__doc__)
