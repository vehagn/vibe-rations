#!/usr/bin/env python3
"""Draws what the gradient and the Hessian's two parts contribute for the report's theory
section, from what tests/report_contributions.rs leaves in the raw directory: the true
model's change, the gradient, the Gauss-Newton and second-order parts for a change inside
the disc and for its mirror image, and one model update each from the gradient alone, from
Gauss-Newton and from the full Hessian.

    python3 report/experiments/theory/contributions.py <raw directory> <data directory>
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)
measured = json.loads((raw / "measured.json").read_text())
facts = measured["facts"]

# Each picture is a node a pixel, enlarged so that LaTeX doesn't blur it.
SCALE = 3


def rows(name: str) -> list[list[float]]:
    (nz, nx), flat = reportlib.load_npy(raw / f"{name}.npy")
    return [list(flat[k * nx : (k + 1) * nx]) for k in range(nz)]


def peak(*fields: list[list[float]]) -> float:
    return max(abs(v) for f in fields for row in f for v in row) or 1.0


def draw(name: str, field: list[list[float]], top: float, colormap: str) -> None:
    reportlib.write_png(data / f"{name}.png", field, -top, top, colormap, SCALE)


# Models and their changes in viridis, signed fields in the diverging map, every range
# symmetric about zero.
true_vs = rows("true_vs")
true_top = peak(true_vs)
draw("true_vs", true_vs, true_top, "viridis")
gradient = rows("gradient")
draw("gradient", gradient, peak(gradient), "diverging")

# Each part on one scale for both places, so that the two can be compared; the second-order
# part's scale against the Gauss-Newton part's is in values.json.
values = {}
for part in ("gauss_newton", "second_order"):
    fields = {place: rows(f"{part}_{place}") for place in ("inside", "mirror")}
    top = peak(*fields.values())
    for place, field in fields.items():
        draw(f"{part}_{place}", field, top, "diverging")
    values[f"{part}_peak"] = top
values["gauss_newton_over_second_order"] = values["gauss_newton_peak"] / values["second_order_peak"]

# The three updates on one scale.
steps = {name: rows(f"step_{name}") for name in ("gradient", "gauss_newton", "full")}
step_top = peak(*steps.values())
for name, field in steps.items():
    draw(f"step_{name}", field, step_top, "viridis")

for place, part in measured["parts"].items():
    values[f"{place}_x"], values[f"{place}_z"] = part["at"]
    values[f"{place}_second_order_percent"] = 100 * part["second_over_gauss_newton"]
    values[f"{place}_gauss_newton_curvature"] = part["gauss_newton_curvature"]
    values[f"{place}_second_order_curvature"] = part["second_order_curvature"]
    # How much the second-order part adds to the curvature along the change, v'Sv / v'Gv.
    values[f"{place}_curvature_percent"] = (
        100 * part["second_order_curvature"] / part["gauss_newton_curvature"]
    )
for name, step in measured["steps"].items():
    values[f"step_{name}_misfit_percent"] = 100 * step["misfit"]
    values[f"step_{name}_products"] = step["products"]
    values[f"step_{name}_trials"] = step["trials"]
    if "negative_curvature" in step:
        values[f"step_{name}_negative_curvature"] = step["negative_curvature"]
        values[f"step_{name}_residual"] = step["residual"]

values.update(
    {
        "misfit": measured["misfit"],
        "x_min": facts["extent"][0],
        "x_max": facts["extent"][1],
        "z_min": facts["extent"][2],
        "z_max": facts["extent"][3],
        "shots": len(facts["shots"]),
        "shot_first_x": facts["shots"][0],
        "shot_last_x": facts["shots"][-1],
        "shot_spacing": facts["shots"][1] - facts["shots"][0],
        "line_from": facts["line"][0],
        "line_to": facts["line"][1],
        "line_z": facts["line"][2],
        "receivers": facts["line"][3],
        "disc_x": facts["disc"][0],
        "disc_z": facts["disc"][1],
        "disc_radius": facts["disc"][2],
        "mirror_line_x": facts["mirror_x"],
        "change_width": facts["change"][0],
        "change_percent": 100 * facts["change"][1],
        "fixed_above": facts["fixed_above"],
        "products": facts["products"],
        "tolerance": facts["tolerance"],
        "frequency": facts["frequency"],
        "spacing": facts["spacing"],
        "true_vs_percent": 100 * true_top,
        "step_percent": 100 * step_top,
    }
)
reportlib.write_values(data, values)
