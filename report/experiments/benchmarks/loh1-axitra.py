#!/usr/bin/env python3
"""LOH.1 against a second reference, computed with Axitra, a discrete-wavenumber code for
point sources in flat layers (Cotton & Coutant 1997; examples/loh1/axitra.sh builds it):
the organisers' reference, SW4 and this solver measured against it, at the last station
and, for the solver, at all ten.

    python3 report/experiments/benchmarks/loh1-axitra.py run <raw>
    python3 report/experiments/benchmarks/loh1-axitra.py reduce <data directory of benchmarks> <raw> <data>

`run` writes Axitra's inputs and runs it for three cases: LOH.1 at the ten stations, the
same with other settings of its own (a longer record, a longer period across and another
damping), and a homogeneous full space, which has a closed form (Aki & Richards 2002,
eq. 4.32). Axitra writes the displacement's spectrum for six elementary sources at complex
frequencies; `reduce` turns it into velocity for the test's source here, in double
precision, and compares. The other codes' traces are the committed ones of benchmarks/loh1,
loh1-fine (stations.csv: every station), loh1-sw4 and loh1-sw4-fine (traces.csv: the last
station), at the reference's times, every other sample. A misfit is the measure
(\\ref{eq:benchmarks:l2}) of the report with Axitra's trace in the reference's place.
"""

import array
import cmath
import csv
import math
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
AXITRA = ROOT / "data/loh1/axitra/MOMENT_DISP_F90_OPENMP/src/axitra"
PARTS = ("r", "t", "v")

# LOH.1 (Day et al. 2001): a 1 km layer over a half-space, depth of each top, vp, vs, rho,
# and Qp, Qs so large that the medium is elastic.
ELASTIC = 1e10
LAYERS = [(0.0, 4000.0, 2000.0, 2600.0), (1000.0, 6000.0, 3464.0, 2700.0)]
# The source at the origin, 2 km deep (Axitra's depth points down), Mxy = 1e18 N m with a
# moment rate that is a Gaussian of spread 0.06 s centred at 6 spreads, as benchmarks/loh1
# runs it; the stations along (0.6, 0.8) at 1 to 10 km. Axitra's x and y are the solver's.
DEPTH = 2000.0
MOMENT = 1e18
SPREAD = 0.06
STATIONS = [(600.0 * k, 800.0 * k) for k in range(1, 11)]
# The committed traces' samples: the reference's 8 ms, every other one, up to the window.
INTERVAL = 0.016
COUNT = 563
# No wave reaches the last station before this time (s), as loh1-codes.py takes it.
QUIET = 1.8

# Axitra's settings: the record's length (s; a power of two times the interval, so that its
# samples are the committed ones), the highest frequency (Hz; the source's spectrum is
# 1e-13 of its peak at 20 Hz), the period across (m; the images of the source it implies
# arrive after the record ends) and the damping of the frequencies' imaginary part.
CASES = {
    "loh1": {"length": 2048 * INTERVAL, "fmax": 25.0, "period": 400e3, "damping": 2.0},
    "settings": {"length": 4096 * INTERVAL, "fmax": 25.0, "period": 600e3, "damping": 3.0},
    "fullspace": {"length": 2048 * INTERVAL, "fmax": 25.0, "period": 400e3, "damping": 2.0},
}
# The full space has the half-space's properties; two of the stations' positions, now
# 2 km above the source in an unbounded medium, one where the near field matters.
FULLSPACE = [(0.0,) + LAYERS[1][1:]]
FULLSPACE_STATIONS = [STATIONS[0], STATIONS[-1]]


def run(raw: Path) -> None:
    if not AXITRA.exists():
        sys.exit(f"{AXITRA} is missing: run examples/loh1/axitra.sh")
    for name, case in CASES.items():
        directory = raw / name
        directory.mkdir(parents=True, exist_ok=True)
        full = name == "fullspace"
        layers = FULLSPACE if full else LAYERS
        stations = FULLSPACE_STATIONS if full else STATIONS
        frequencies = round(case["fmax"] * case["length"]) + 1
        lines = [
            " &input",
            f" nfreq={frequencies},tl={case['length']},aw={case['damping']},"
            f"xl={case['period']},ikmax=200000,",
            f" latlon=.false.,freesurface={'.false.' if full else '.true.'},"
            'sourcefile="source",statfile="station"',
            " //",
        ]
        lines += [" ".join(f"{v:.6f}" for v in layer) + f" {ELASTIC:g} {ELASTIC:g}" for layer in layers]
        (directory / "axi.data").write_text("\n".join(lines) + "\n")
        (directory / "source").write_text(f"1 0.0 0.0 {DEPTH}\n")
        (directory / "station").write_text(
            "".join(f"{k} {x} {y} 0.0\n" for k, (x, y) in enumerate(stations, start=1))
        )
        for stale in ("axi.res", "axi.head"):
            (directory / stale).unlink(missing_ok=True)
        subprocess.run([str(AXITRA)], cwd=directory, check=True, stdout=subprocess.DEVNULL)
        print(f"{name}: {frequencies} frequencies", flush=True)


def fft(x: list[complex]) -> list[complex]:
    """The discrete Fourier transform, sum of x_k exp(-2 pi i j k / n), n a power of two."""
    n = len(x)
    if n == 1:
        return x
    even, odd = fft(x[0::2]), fft(x[1::2])
    turned = [cmath.exp(-2j * math.pi * k / n) * o for k, o in enumerate(odd)]
    return [e + t for e, t in zip(even, turned)] + [e - t for e, t in zip(even, turned)]


def spectra(directory: Path, stations: int) -> tuple[list[dict[str, list[complex]]], float, float]:
    """Axitra's velocity at each station for the test's source as spectra at its complex
    frequencies, x, y and z the solver's (z down), with the record's length and the
    frequencies' imaginary part."""
    case = CASES[directory.name]
    length, damping = case["length"], case["damping"]
    values = array.array("d")
    values.frombytes((directory / "axi.res").read_bytes())
    if sys.byteorder != "little":
        values.byteswap()
    # Per frequency: for each station, its x, y and z (up) for six elementary sources, the
    # first being Mxy + Myx, whose coefficient for Mxy = M0 is M0.
    per_frequency = stations * 3 * 6
    frequencies = len(values) // (2 * per_frequency)
    imaginary = -math.pi * damping / length
    result = []
    for s in range(stations):
        components = []
        for c in range(3):
            spectrum = []
            for f in range(frequencies):
                k = 2 * (f * per_frequency + (s * 3 + c) * 6)
                green = complex(values[k], values[k + 1])
                omega = complex(2 * math.pi * f / length, imaginary)
                rate = cmath.exp(-1j * omega * 6 * SPREAD - 0.5 * (SPREAD * omega) ** 2)
                spectrum.append(green * MOMENT * rate * (-1 if c == 2 else 1))
            components.append(spectrum)
        result.append(dict(zip("xyz", components)))
    return result, length, imaginary


def samples(spectrum: list[complex], length: float, imaginary: float, shift: float = 0.0) -> list[float]:
    """The trace of a spectrum on the committed samples, delayed by `shift` (s)."""
    n = round(length / INTERVAL)
    full = [0j] * n
    for f, value in enumerate(spectrum):
        omega = complex(2 * math.pi * f / length, imaginary)
        full[f] = (1 if f == 0 else 2) * value * cmath.exp(-1j * omega * shift)
    # The sum over frequencies of full_f exp(i omega_f t), by the transform of the
    # conjugate; then the damping undone and the sum scaled to an integral.
    summed = fft([z.conjugate() for z in full])
    return [summed[i].real / length * math.exp(-imaginary * i * INTERVAL) for i in range(COUNT)]


def velocity(directory: Path, stations: int) -> list[dict[str, list[float]]]:
    """Axitra's velocity at each station on the committed samples."""
    result, length, imaginary = spectra(directory, stations)
    return [{c: samples(station[c], length, imaginary) for c in "xyz"} for station in result]


def turned(station: dict[str, list[float]], k: int) -> dict[str, list[float]]:
    """Radial, transverse and vertical about the epicentre for station k (from 1)."""
    distance = math.hypot(*STATIONS[k - 1])
    c, s = STATIONS[k - 1][0] / distance, STATIONS[k - 1][1] / distance
    return {
        "r": [c * a + s * b for a, b in zip(station["x"], station["y"])],
        "t": [-s * a + c * b for a, b in zip(station["x"], station["y"])],
        "v": station["z"],
    }


def exact_fullspace(position: tuple[float, float]) -> dict[str, list[float]]:
    """The velocity in a homogeneous full space for Mxy = Myx = M0 and the Gaussian moment
    rate: Aki & Richards' (4.32) differentiated in time, its near-field integral in closed
    form, with x, y and z (down) the solver's."""
    _, alpha, beta, rho = FULLSPACE[0]
    offset = (position[0], position[1], -DEPTH)
    r = math.sqrt(sum(v * v for v in offset))
    g = [v / r for v in offset]
    delay = 6 * SPREAD

    def b(t: float) -> float:
        return math.exp(-0.5 * ((t - delay) / SPREAD) ** 2) / (math.sqrt(2 * math.pi) * SPREAD)

    def big_b(t: float) -> float:
        return 0.5 * (1 + math.erf((t - delay) / (math.sqrt(2) * SPREAD)))

    def db(t: float) -> float:
        return -(t - delay) / SPREAD**2 * b(t)

    ta, tb = r / alpha, r / beta
    result = []
    for n in range(3):
        near = middle_p = middle_s = far_p = far_s = 0.0
        for p, q in ((0, 1), (1, 0)):
            d = [[1.0 if i == j else 0.0 for j in range(3)] for i in range(3)]
            near += 15 * g[n] * g[p] * g[q] - 3 * g[n] * d[p][q] - 3 * g[p] * d[n][q] - 3 * g[q] * d[n][p]
            middle_p += 6 * g[n] * g[p] * g[q] - g[n] * d[p][q] - g[p] * d[n][q] - g[q] * d[n][p]
            middle_s += 6 * g[n] * g[p] * g[q] - g[n] * d[p][q] - g[p] * d[n][q] - 2 * g[q] * d[n][p]
            far_p += g[n] * g[p] * g[q]
            far_s += (g[n] * g[p] - d[n][p]) * g[q]
        scale = MOMENT / (4 * math.pi * rho)
        trace = []
        for i in range(COUNT):
            t = i * INTERVAL
            # The integral of tau times the moment rate at t - tau, tau from r/alpha to r/beta.
            integral = (t - delay) * (big_b(t - ta) - big_b(t - tb)) + SPREAD**2 * (b(t - ta) - b(t - tb))
            trace.append(
                scale
                * (
                    near / r**4 * integral
                    + middle_p / (alpha**2 * r**2) * b(t - ta)
                    - middle_s / (beta**2 * r**2) * b(t - tb)
                    + far_p / (alpha**3 * r) * db(t - ta)
                    - far_s / (beta**3 * r) * db(t - tb)
                )
            )
        result.append(trace)
    return {"x": result[0], "y": result[1], "z": result[2]}


def norm(a: list[float]) -> float:
    return math.sqrt(sum(x * x for x in a))


def misfit(trace: list[float], reference: list[float]) -> float:
    return 100 * norm([x - y for x, y in zip(trace, reference)]) / norm(reference)


def excess(trace: list[float], reference: list[float]) -> float:
    """How much larger than the reference the trace is, in percent: the least-squares
    factor that scales the reference onto it, less one."""
    return 100 * (sum(x * y for x, y in zip(trace, reference)) / sum(y * y for y in reference) - 1)


def worst(a: list[dict[str, list[float]]], b: list[dict[str, list[float]]]) -> float:
    """The largest difference between two sets of traces, station by station, over the norm
    of the station's largest component of b, in percent."""
    result = 0.0
    for one, other in zip(a, b):
        largest = max(norm(other[c]) for c in "xyz")
        for c in "xyz":
            result = max(result, 100 * norm([x - y for x, y in zip(one[c], other[c])]) / largest)
    return result


def table(path: Path) -> dict[str, list[float]]:
    with path.open() as file:
        rows = list(csv.DictReader(file))
    return {name: [float(row[name]) for row in rows] for name in rows[0]}


def limit(traces: dict[str, list[float]], spacings: dict[str, float], orders: list[int]) -> list[float]:
    """The traces extrapolated to zero spacing for an error that is a sum of powers of the
    spacing, one per grid less one: the weights that make u(h) = u0 + sum c_p h^p exact."""
    names = list(traces)
    size = len(names)
    rows = [[1.0] + [spacings[name] ** p for p in orders] for name in names]
    # The first row of the inverse of `rows`, by solving rows^T w = e0.
    matrix = [[rows[j][i] for j in range(size)] + [1.0 if i == 0 else 0.0] for i in range(size)]
    for col in range(size):
        pivot = max(range(col, size), key=lambda i: abs(matrix[i][col]))
        matrix[col], matrix[pivot] = matrix[pivot], matrix[col]
        for i in range(size):
            if i != col:
                factor = matrix[i][col] / matrix[col][col]
                matrix[i] = [a - factor * b for a, b in zip(matrix[i], matrix[col])]
    weights = [matrix[i][size] / matrix[i][i] for i in range(size)]
    return [sum(w * traces[name][i] for w, name in zip(weights, names)) for i in range(COUNT)]


def reduce(benchmarks: Path, raw: Path, data: Path) -> None:
    data.mkdir(parents=True, exist_ok=True)
    values = {
        "spread": SPREAD,
        "quiet": QUIET,
        "fmax": CASES["loh1"]["fmax"],
        "length": CASES["loh1"]["length"],
        "period_km": CASES["loh1"]["period"] / 1e3,
    }

    # Axitra against the closed form, and against itself with other settings.
    full = velocity(raw / "fullspace", len(FULLSPACE_STATIONS))
    values["fullspace_worst"] = worst(full, [exact_fullspace(p) for p in FULLSPACE_STATIONS])
    axitra = velocity(raw / "loh1", len(STATIONS))
    values["settings_worst"] = worst(velocity(raw / "settings", len(STATIONS)), axitra)
    reference = {k: turned(axitra[k - 1], k) for k in range(1, 11)}
    last = reference[10]

    loh1, fine = table(benchmarks / "loh1/traces.csv"), table(benchmarks / "loh1-fine/traces.csv")
    sw4 = table(benchmarks / "loh1-sw4/traces.csv") | table(benchmarks / "loh1-sw4-fine/traces.csv")
    stations = table(benchmarks / "loh1/stations.csv") | table(benchmarks / "loh1-fine/stations.csv")
    for columns in (loh1, fine, sw4, stations):
        if any(abs(t - i * INTERVAL) > 1e-9 for i, t in enumerate(columns["t"])) or len(columns["t"]) != COUNT:
            sys.exit("the committed traces are not on the reference's samples")

    # The organisers' reference against Axitra, and what each holds before any wave arrives.
    quiet = [i for i in range(COUNT) if i * INTERVAL < QUIET]
    for key in PARTS:
        peer = loh1[f"exact_{key}"]
        values[f"peer_l2_{key}"] = misfit(peer, last[key])
        values[f"peer_excess_{key}"] = excess(peer, last[key])
        values[f"peer_deficit_{key}"] = -values[f"peer_excess_{key}"]
        values[f"peer_quiet_{key}"] = 100 * norm([peer[i] for i in quiet]) / norm(peer)
        values[f"axitra_quiet_{key}"] = 100 * norm([last[key][i] for i in quiet]) / norm(last[key])

    # How it differs: the delay (s) and the factor that bring Axitra's trace closest to it,
    # searched every 0.1 ms, and what is left then, as a part of Axitra's norm.
    spectrum, length, imaginary = spectra(raw / "loh1", len(STATIONS))
    last_spectrum = turned(spectrum[-1], 10)
    for key in PARTS:
        peer = loh1[f"exact_{key}"]
        best = (math.inf, 0.0, 1.0)
        for step in range(-50, 51):
            trace = samples(last_spectrum[key], length, imaginary, step * 1e-4)
            factor = sum(x * y for x, y in zip(peer, trace)) / sum(y * y for y in trace)
            left = 100 * norm([x - factor * y for x, y in zip(peer, trace)]) / norm(trace)
            best = min(best, (left, step * 1e-4, factor))
        values[f"peer_delay_ms_{key}"] = 1e3 * best[1]
        values[f"peer_factor_{key}"] = best[2]
        values[f"peer_left_{key}"] = best[0]

    # This solver at every station: its grids and their limits, for an error of second order
    # from the two finest (as benchmarks/loh1-limit takes it) and of first and second order
    # from the three finest.
    spacings = {"h50": 50.0, "h33": 100 / 3, "h25": 25.0}
    ours = {}
    for k in range(1, 11):
        grids = {name: {key: stations[f"{name}_{k}_{key}"] for key in PARTS} for name in spacings}
        ours[k] = dict(grids)
        for key in PARTS:
            ours[k].setdefault("limit2", {})[key] = limit(
                {n: grids[n][key] for n in ("h33", "h25")}, spacings, [2]
            )
            ours[k].setdefault("limit12", {})[key] = limit(
                {n: grids[n][key] for n in ("h50", "h33", "h25")}, spacings, [1, 2]
            )
    names = ("h50", "h33", "h25", "limit2", "limit12")
    header = ["km"] + [f"{name}_{key}" for name in names for key in PARTS]
    rows = []
    for k in range(1, 11):
        row = [k] + [misfit(ours[k][name][key], reference[k][key]) for name in names for key in PARTS]
        rows.append(row)
        if k in (1, 10):
            for column, value in zip(header[1:], row[1:]):
                values[f"km{k}_{column}"] = value
    reportlib.write_csv(data / "offsets.csv", header, rows)
    for name in names:
        for key in PARTS:
            column = [row[header.index(f"{name}_{key}")] for row in rows]
            values[f"{name}_{key}_min"], values[f"{name}_{key}_max"] = min(column), max(column)
    for name in ("limit2", "limit12"):
        values[f"{name}_worst"] = max(
            max(row[header.index(f"{name}_{key}")] for row in rows) for key in PARTS
        )

    # Every code at the last station against Axitra, and SW4's limit from its two refined
    # grids for an error of fourth order, its scheme's.
    candidates = {"peer": {key: loh1[f"exact_{key}"] for key in PARTS}}
    for name in ("h50", "h25", "limit2", "limit12"):
        candidates[name] = ours[10][name]
    for name in ("s50", "m50", "m25"):
        candidates[name] = {key: sw4[f"{name}_{key}"] for key in PARTS}
    candidates["sw4limit"] = {
        key: [y + (y - x) / 15 for x, y in zip(sw4[f"m50_{key}"], sw4[f"m25_{key}"])] for key in PARTS
    }
    header = ["run"] + [f"{m}_{key}" for m in ("l2", "excess") for key in PARTS]
    rows = []
    for name, trace in candidates.items():
        row = [name] + [misfit(trace[key], last[key]) for key in PARTS]
        row += [excess(trace[key], last[key]) for key in PARTS]
        rows.append(row)
        for column, value in zip(header[1:], row[1:]):
            values[f"{name}_{column}"] = value
        for m in ("l2", "excess"):
            values[f"{name}_{m}_mean"] = sum(values[f"{name}_{m}_{key}"] for key in PARTS) / 3
    values["peer_deficit_mean"] = -values["peer_excess_mean"]
    reportlib.write_csv(data / "last.csv", header, rows)

    # The curves: Axitra's traces at the last station, and each other trace less them.
    header, columns = ["t"], [[i * INTERVAL for i in range(COUNT)]]
    for key in PARTS:
        header.append(f"axitra_{key}")
        columns.append(last[key])
        for name in ("peer", "m25", "limit12"):
            header.append(f"{name}_diff_{key}")
            columns.append([x - y for x, y in zip(candidates[name][key], last[key])])
    reportlib.write_csv(data / "traces.csv", header, ([c[i] for c in columns] for i in range(COUNT)))
    reportlib.write_values(data, values)
    print({k: round(v, 3) for k, v in values.items() if isinstance(v, float)})


if __name__ == "__main__":
    if sys.argv[1] == "run":
        run(Path(sys.argv[2]))
    else:
        reduce(Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4]))
