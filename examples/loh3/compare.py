#!/usr/bin/env python3
"""LOH.3 (examples/loh3.toml) at the station 10 km from the epicentre against two references:
the frequency–wavenumber solution the test's organisers distributed (examples/loh3/fetch.sh
fetches it) and, when it is built, Axitra's (examples/loh1/axitra.sh), a discrete-wavenumber
code for point sources in flat layers (Cotton & Coutant 1997).

    python3 examples/loh3/compare.py <run's output directory>...

For each run: the misfit of the radial, transverse and vertical velocity over the test's
9 s, as the L2 misfit and as the envelope and phase misfits of Kristeková et al. (2006),
which report/experiments/benchmarks/loh1.py computes for LOH.1; this script borrows its
reader and measures. The references are convolved with the run's own moment rate, a
Gaussian whose spread is read from its run.json.

Both references take Q as exactly constant, where the solver holds it within 5% with three
mechanisms, so a part of each misfit is the medium's, not the grid's. Axitra gives the wave
speeds a constant-Q medium has at 1 Hz (Kjartansson 1979: c ∝ f^γ, γ = atan(1/Q)/π); the
test gives them at 2.5 Hz, so they are taken down to 1 Hz for it.
"""

import array
import cmath
import json
import math
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "report/experiments/benchmarks"))
import loh1  # noqa: E402

REFERENCE = ROOT / "data/loh3/LOH.3_prose_corrected"
AXITRA = ROOT / "data/loh1/axitra/MOMENT_DISP_F90_OPENMP/src/axitra"
WORK = ROOT / "data/loh3/axitra"
PARTS = ("r", "t", "v")

# The test: depth of each layer's top (m), vp, vs (m/s, at REFERENCE_FREQUENCY), density,
# Qp and Qs; the source 2 km deep with Mxy = 1e18 N m; the last station at (6, 8) km.
LAYERS = [
    (0.0, 4000.0, 2000.0, 2600.0, 120.0, 40.0),
    (1000.0, 6000.0, 3464.0, 2700.0, 155.9, 69.3),
]
REFERENCE_FREQUENCY = 2.5
AXITRA_FREQUENCY = 1.0
DEPTH = 2000.0
MOMENT = 1e18
STATION = (6000.0, 8000.0)
# Axitra's settings, as LOH.1's second reference settled them: the record's length in
# samples of the reference's 8 ms, the highest frequency (Hz), the period across (m) and the
# damping of the frequencies' imaginary part.
SAMPLES = 4096
HIGHEST = 25.0
PERIOD = 400e3
DAMPING = 2.0


def at_one_hertz(speed: float, quality: float) -> float:
    """The phase speed at Axitra's frequency of a constant-Q medium that has `speed` at the
    test's."""
    gamma = math.atan(1 / quality) / math.pi
    return speed * (AXITRA_FREQUENCY / REFERENCE_FREQUENCY) ** gamma


def run_axitra(length: float) -> None:
    WORK.mkdir(parents=True, exist_ok=True)
    frequencies = round(HIGHEST * length) + 1
    lines = [
        " &input",
        f" nfreq={frequencies},tl={length},aw={DAMPING},xl={PERIOD},ikmax=200000,",
        ' latlon=.false.,freesurface=.true.,sourcefile="source",statfile="station"',
        " //",
    ]
    for top, vp, vs, rho, qp, qs in LAYERS:
        lines.append(
            f"{top:.6f} {at_one_hertz(vp, qp):.6f} {at_one_hertz(vs, qs):.6f} {rho:.6f} {qp:g} {qs:g}"
        )
    (WORK / "axi.data").write_text("\n".join(lines) + "\n")
    (WORK / "source").write_text(f"1 0.0 0.0 {DEPTH}\n")
    (WORK / "station").write_text(f"1 {STATION[0]} {STATION[1]} 0.0\n")
    for stale in ("axi.res", "axi.head"):
        (WORK / stale).unlink(missing_ok=True)
    subprocess.run([str(AXITRA)], cwd=WORK, check=True, stdout=subprocess.DEVNULL)


def fft(x: list[complex]) -> list[complex]:
    """The discrete Fourier transform, sum of x_k exp(-2 pi i j k / n), n a power of two."""
    n = len(x)
    if n == 1:
        return x
    even, odd = fft(x[0::2]), fft(x[1::2])
    turned = [cmath.exp(-2j * math.pi * k / n) * o for k, o in enumerate(odd)]
    return [e + t for e, t in zip(even, turned)] + [e - t for e, t in zip(even, turned)]


def axitra(dt: float, count: int, spread: float) -> dict[str, list[float]]:
    """Axitra's velocity at the station for the Gaussian moment rate of that spread, on
    `count` samples `dt` apart: its displacement spectrum for a moment's step at complex
    frequencies, times the moment rate's spectrum, summed back with the damping undone."""
    length = SAMPLES * dt
    run_axitra(length)
    values = array.array("d")
    values.frombytes((WORK / "axi.res").read_bytes())
    if sys.byteorder != "little":
        values.byteswap()
    # Per frequency: x, y and z (up) for six elementary sources, the first being Mxy + Myx,
    # whose coefficient for Mxy = M0 is M0.
    per_frequency = 3 * 6
    frequencies = len(values) // (2 * per_frequency)
    imaginary = -math.pi * DAMPING / length
    components = {}
    for c, name in enumerate("xyz"):
        full = [0j] * SAMPLES
        for f in range(frequencies):
            k = 2 * (f * per_frequency + c * 6)
            green = complex(values[k], values[k + 1])
            omega = complex(2 * math.pi * f / length, imaginary)
            rate = cmath.exp(-1j * omega * 6 * spread - 0.5 * (spread * omega) ** 2)
            full[f] = (1 if f == 0 else 2) * green * MOMENT * rate * (-1 if c == 2 else 1)
        summed = fft([z.conjugate() for z in full])
        components[name] = [
            summed[i].real / length * math.exp(-imaginary * i * dt) for i in range(count)
        ]
    distance = math.hypot(*STATION)
    cos, sin = STATION[0] / distance, STATION[1] / distance
    return {
        "r": [cos * x + sin * y for x, y in zip(components["x"], components["y"])],
        "t": [-sin * x + cos * y for x, y in zip(components["x"], components["y"])],
        "v": components["z"],
    }


def measures(wavelets, trace: dict, reference: dict) -> str:
    """L2, envelope and phase misfits (%) of each part of `trace` against `reference`."""
    cells = []
    for key in PARTS:
        em, pm = loh1.envelope_and_phase(
            wavelets.transform(trace[key]), wavelets.transform(reference[key])
        )
        l2 = loh1.l2(trace[key], reference[key])
        cells.append(f"{key}: L2 {100 * l2:5.2f}  EM {100 * em:5.2f}  PM {100 * pm:5.2f}")
    return "   ".join(cells)


def main(directories: list[Path]) -> None:
    if not directories:
        sys.exit(__doc__)
    if not REFERENCE.exists():
        sys.exit(f"{REFERENCE} is missing: run examples/loh3/fetch.sh")
    loh1.REFERENCE = REFERENCE
    spreads = {}
    for directory in directories:
        facts = json.loads((directory / "run.json").read_text())
        frequency = facts["sources"][0]["dominant_frequency"]
        spreads[directory] = round(1 / (math.pi * frequency * math.sqrt(2)), 6)
    for spread in sorted(set(spreads.values())):
        dt, published = loh1.reference(spread)
        count = len(published["r"])
        wavelets = loh1.Wavelets(count, dt)
        print(f"moment rate: a Gaussian of spread {spread} s; misfits in % over {loh1.WINDOW} s")
        second = None
        if AXITRA.exists():
            second = axitra(dt, count, spread)
            print(f"  the published reference against Axitra:\n    {measures(wavelets, published, second)}")
        else:
            print(f"  ({AXITRA.relative_to(ROOT)} is missing: examples/loh1/axitra.sh builds it)")
        for directory in directories:
            if spreads[directory] != spread:
                continue
            trace = loh1.station(directory, dt, count)
            print(f"  {directory} against the published reference:\n    {measures(wavelets, trace, published)}")
            if second:
                print(f"  {directory} against Axitra:\n    {measures(wavelets, trace, second)}")


if __name__ == "__main__":
    main([Path(arg) for arg in sys.argv[1:]])
