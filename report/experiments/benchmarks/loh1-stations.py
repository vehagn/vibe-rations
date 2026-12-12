#!/usr/bin/env python3
"""LOH.1's velocity at all ten stations, 1 to 10 km from the epicentre, for the runs given:
what benchmarks/loh1-axitra compares with a second reference to see the error grow with
offset (benchmarks/loh1 itself keeps only the station 10 km out).

    python3 report/experiments/benchmarks/loh1-stations.py <raw> <data> <run>...

Each run's traces are turned to radial and transverse about the epicentre and interpolated
as loh1.py interpolates the last station's, onto the reference's 8 ms samples over the
test's window, and every other sample is kept, as traces.csv keeps them. stations.csv has
the time and a column `<run>_<k>_<part>` for station k (k km out) and part r, t or v.
"""

import csv
import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

# The reference's sample interval (s) and the test's window (s), as loh1.py has them.
INTERVAL = 0.008
WINDOW = 9.0
PARTS = ("r", "t", "v")


def stations(directory: Path) -> list[dict[str, list[float]]]:
    """Every station's radial, transverse and vertical velocity on the reference's samples,
    nearest first."""
    facts = json.loads((directory / "run.json").read_text())
    (source,) = facts["sources"]
    x0, y0 = source["position"][0], source["position"][1]
    (samples,), times = reportlib.load_npy(directory / "time.npy")
    first, interval = times[0], (times[-1] - times[0]) / (samples - 1)
    values = {}
    for component in ("vx", "vy", "vz"):
        (_, n), values[component] = reportlib.load_npy(directory / f"{component}.npy")
    with (directory / "receivers.csv").open() as file:
        positions = [(float(row["x"]), float(row["y"])) for row in csv.DictReader(file)]
    wanted = round(WINDOW / INTERVAL) + 1

    def cubic(series, offset: int, t: float) -> float:
        x = (t - first) / interval
        i = min(max(math.floor(x), 1), samples - 3)
        u = x - i
        return (
            -u * (u - 1) * (u - 2) / 6 * series[offset + i - 1]
            + (u + 1) * (u - 1) * (u - 2) / 2 * series[offset + i]
            - (u + 1) * u * (u - 2) / 2 * series[offset + i + 1]
            + (u + 1) * u * (u - 1) / 6 * series[offset + i + 2]
        )

    result = []
    for k, (x, y) in enumerate(positions):
        distance = math.hypot(x - x0, y - y0)
        c, s = (x - x0) / distance, (y - y0) / distance
        vx = [cubic(values["vx"], k * n, i * INTERVAL) for i in range(wanted)]
        vy = [cubic(values["vy"], k * n, i * INTERVAL) for i in range(wanted)]
        vz = [cubic(values["vz"], k * n, i * INTERVAL) for i in range(wanted)]
        result.append(
            {
                "distance": distance,
                "r": [c * a + s * b for a, b in zip(vx, vy)],
                "t": [-s * a + c * b for a, b in zip(vx, vy)],
                "v": vz,
            }
        )
    return result


def main() -> None:
    raw, data, names = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3:]
    data.mkdir(parents=True, exist_ok=True)
    header, columns = ["t"], []
    count = round(WINDOW / INTERVAL) + 1
    columns.append([i * INTERVAL for i in range(count)])
    for name in names:
        for k, station in enumerate(stations(raw / name), start=1):
            if abs(station["distance"] - 1000 * k) > 1e-6:
                sys.exit(f"{name}: station {k} is {station['distance']} m out, not {k} km")
            for part in PARTS:
                header.append(f"{name}_{k}_{part}")
                columns.append(station[part])
    reportlib.write_csv(
        data / "stations.csv", header, ([c[i] for c in columns] for i in range(0, count, 2))
    )


if __name__ == "__main__":
    main()
