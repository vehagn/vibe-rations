#!/usr/bin/env python3
"""Draws the wavefields of one Hessian product for the report's theory section: the vertical
velocity of each field at a few times, the true model, the model's change, and the gradient
and the product's parts in v_s, from what studies/report_wavefields.rs leaves in the raw
directory.

    python3 report/experiments/theory/wavefields.py <raw directory> <data directory>
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)
measured = json.loads((raw / "measured.json").read_text())
facts = measured.pop("facts")

# Each picture is a node a pixel, enlarged so that LaTeX doesn't blur it.
SCALE = 3
# A field is drawn up to this fraction of its largest value over the times shown, so the
# weaker parts of it show; the rest saturates.
CLIP = 0.6
# The times the figure shows, of those the test kept.
SHOWN = facts["shown"]


def rows(path: Path) -> list[list[float]]:
    (nz, nx), flat = reportlib.load_npy(path)
    return [list(flat[k * nx : (k + 1) * nx]) for k in range(nz)]


def peak(fields: list[list[list[float]]]) -> float:
    return max(abs(v) for f in fields for row in f for v in row) or 1.0


values = dict(measured)
fields = ["forward", "adjoint", "born", "changed_gauss_newton", "changed_second_order"]
for name in fields:
    snapshots = [rows(raw / f"{name}_{t}.npy") for t in SHOWN]
    top = CLIP * peak(snapshots)
    for t, snapshot in zip(SHOWN, snapshots):
        reportlib.write_png(data / f"{name}_{t}.png", snapshot, -top, top, "diverging", SCALE)

# The true model in v_s, in viridis, the report's map for models.
true_vs = rows(raw / "true_vs.npy")
lo, hi = min(map(min, true_vs)), max(map(max, true_vs))
reportlib.write_png(data / "true_vs.png", true_vs, lo, hi, "viridis", SCALE)
values["true_vs_min"], values["true_vs_max"] = lo, hi

# The model's change, the gradient and the product's parts, each on its own scale, symmetric
# about zero. How large the parts are against each other is in values.json.
for name in ("change", "gradient", "product", "product_gauss_newton", "product_second_order"):
    field = rows(raw / f"{name}.npy")
    top = peak([field])
    reportlib.write_png(data / f"{name}.png", field, -top, top, "diverging", SCALE)

values.update(
    {
        "x_min": facts["extent"][0],
        "x_max": facts["extent"][1],
        "z_min": facts["extent"][2],
        "z_max": facts["extent"][3],
        "source_x": facts["source"][0],
        "source_z": facts["source"][1],
        "line_from": facts["line"][0],
        "line_to": facts["line"][1],
        "line_z": facts["line"][2],
        "receivers": facts["line"][3],
        "disc_x": facts["disc"][0],
        "disc_z": facts["disc"][1],
        "disc_radius": facts["disc"][2],
        "change_x": facts["change_at"][0],
        "change_z": facts["change_at"][1],
        "change_width": facts["change_at"][2],
        "change_percent": 100 * facts["change_at"][3],
        "frequency": facts["frequency"],
        "spacing": facts["spacing"],
        "clip_percent": 100 * CLIP,
        "second_order_percent": 100 * measured["second_order_over_gauss_newton"],
    }
)
for i, t in enumerate(SHOWN):
    values[f"time_{i}"] = facts["times"][t]
reportlib.write_values(data, values)
