#!/usr/bin/env python3
"""Draws LOH.1 as examples/loh1.toml sets it up, for the report's picture of the model: the
vertical section through the source along the stations' line, to scale, with the box's
extent, its absorbing layers, the source and the stations.

    python3 report/experiments/benchmarks/loh1-model.py <data directory>

Writes `loh1_vs.png` (the section coloured by vs in viridis, the report's colour map for
models, a pixel every grid spacing), `stations.csv` (each station's distance from the
epicentre along the line) and `values.json`: the section's ends, where the absorbing layers
begin on it, the source's depth and moment, and each layer's top and speeds.
"""

import math
import sys
import tomllib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
CONFIG = ROOT / "examples/loh1.toml"

data = Path(sys.argv[1])
data.mkdir(parents=True, exist_ok=True)
config = tomllib.loads(CONFIG.read_text())

h = config["grid"]["spacing"]
nx, ny, nz = config["grid"]["points"]
size = [(n - 1) * h for n in (nx, ny, nz)]
pml = config["boundary"]["pml_width"] * h
layers = sorted(config["model"]["layer"], key=lambda layer: layer["top"])
(source,) = config["source"]
(line,) = config["receivers"]["line"]
x0, y0, z0 = source["position"]

# The stations' line in the horizontal plane, which must pass through the epicentre.
start, end, count = line["from"], line["to"], line["count"]
dx, dy = end[0] - start[0], end[1] - start[1]
length = math.hypot(dx, dy)
ux, uy = dx / length, dy / length
offset = (start[0] - x0) * uy - (start[1] - y0) * ux
if abs(offset) > 1e-6 * length:
    sys.exit(f"the stations' line misses the epicentre by {offset} m")
stations = [
    ((start[0] + (end[0] - start[0]) * i / (count - 1) - x0) * ux
     + (start[1] + (end[1] - start[1]) * i / (count - 1) - y0) * uy)
    for i in range(count)
]

# The section's ends at the box's sides, and where the side layers begin.
r_min = max((0.0 - x0) / ux if ux > 0 else (size[0] - x0) / ux,
            (0.0 - y0) / uy if uy > 0 else (size[1] - y0) / uy)
r_max = min((size[0] - x0) / ux if ux > 0 else (0.0 - x0) / ux,
            (size[1] - y0) / uy if uy > 0 else (0.0 - y0) / uy)
inner_min = max((pml - x0) / ux if ux > 0 else (size[0] - pml - x0) / ux,
                (pml - y0) / uy if uy > 0 else (size[1] - pml - y0) / uy)
inner_max = min((size[0] - pml - x0) / ux if ux > 0 else (pml - x0) / ux,
                (size[1] - pml - y0) / uy if uy > 0 else (pml - y0) / uy)


def layer_at(z: float) -> dict:
    return [layer for layer in layers if layer["top"] <= z][-1]


# A pixel every grid spacing, at the nodes' depths, coloured by vs.
columns = round((r_max - r_min) / h) + 1
rows = [[layer_at(k * h)["vs"]] * columns for k in range(nz)]
vs = [layer["vs"] for layer in layers]
reportlib.write_png(data / "loh1_vs.png", rows, min(vs), max(vs), "viridis")
reportlib.write_csv(data / "stations.csv", ["r", "z"], [[r, 0.0] for r in stations])

values = {
    "spacing": h,
    "depth": size[2],
    "r_min": r_min,
    "r_max": r_max,
    "inner_min": inner_min,
    "inner_max": inner_max,
    "inner_bottom": size[2] - pml,
    "pml": pml,
    "azimuth_x": ux,
    "azimuth_y": uy,
    "source_depth": z0,
    "moment_xy": source["moment"]["xy"],
    "stations": count,
    "station_first": stations[0],
    "station_last": stations[-1],
    "vs_min": min(vs),
    "vs_max": max(vs),
    "layers": len(layers),
}
for i, layer in enumerate(layers):
    for key in ("top", "vp", "vs", "rho"):
        values[f"layer{i}_{key}"] = layer[key]
reportlib.write_values(data, values)
