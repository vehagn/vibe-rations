#!/usr/bin/env python3
"""Draws what the gradient and the Hessian's two parts contribute for the report's theory
section, from what studies/report_contributions.rs leaves in the raw directory: the true
model's change, the gradient, the Gauss-Newton and second-order parts for a change inside
the disc and for its mirror image, and one model update each from the gradient alone, from
Gauss-Newton and from the full Hessian.

    python3 report/experiments/theory/contributions.py <raw directory> <data directory>
"""

import json
import math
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

# Both changes at once. The product is linear in the change, so each part for both is the sum
# of the two places' parts, and nothing is computed again. The whole product is drawn on its
# own scale, and along the row through both places as a profile, over the Gauss-Newton part's
# peak, which is the same at both places.
both = {}
for part in ("gauss_newton", "second_order"):
    inside, mirror = rows(f"{part}_inside"), rows(f"{part}_mirror")
    both[part] = [[a + b for a, b in zip(ra, rb)] for ra, rb in zip(inside, mirror)]
whole = [
    [g + s for g, s in zip(rg, rs)]
    for rg, rs in zip(both["gauss_newton"], both["second_order"])
]
draw("whole_both", whole, peak(whole), "diverging")
# The second-order part alone, on the second-order row's scale, so that it compares with it.
draw("second_order_both", both["second_order"], values["second_order_peak"], "diverging")

h = facts["spacing"]
x0, z0 = facts["extent"][0] + h / 2, facts["extent"][2] + h / 2
row = round((facts["disc"][1] - z0) / h)
scale = peak(both["gauss_newton"])
reportlib.write_csv(
    data / "profile_both.csv",
    ["x", "gauss_newton", "second_order", "whole"],
    (
        (x0 + i * h, both["gauss_newton"][row][i] / scale,
         both["second_order"][row][i] / scale, whole[row][i] / scale)
        for i in range(len(whole[row]))
    ),
)


def near(field: list[list[float]], x: float, z: float, radius: float) -> list[tuple[float, float]]:
    """(value, the change at its node) within `radius` of (x, z): the change is the
    Gaussian of studies/report_contributions.rs, which is nothing beyond a few widths."""
    width, size = facts["change"]
    out = []
    for k, line in enumerate(field):
        for i, value in enumerate(line):
            r2 = (x0 + i * h - x) ** 2 + (z0 + k * h - z) ** 2
            if r2 <= radius * radius:
                out.append((value, size * math.exp(-r2 / (2 * width * width))))
    return out


# How strongly each place responds when both change: the peak within 100 m, and the
# curvature along its own change, dm_place' H (dm_inside + dm_mirror).
places = {
    "inside": (facts["disc"][0], facts["disc"][1]),
    "mirror": (2 * facts["mirror_x"] - facts["disc"][0], facts["disc"][1]),
}
fields = {"gauss_newton": both["gauss_newton"], "second_order": both["second_order"], "whole": whole}
for name, field in fields.items():
    for place, (x, z) in places.items():
        pairs = near(field, x, z, 100.0)
        values[f"both_{name}_{place}_peak"] = max(abs(v) for v, _ in pairs)
        values[f"both_{name}_{place}_curvature"] = sum(v * c for v, c in pairs)
    for kind in ("peak", "curvature"):
        values[f"both_{name}_{kind}_percent"] = 100 * (
            values[f"both_{name}_inside_{kind}"] / values[f"both_{name}_mirror_{kind}"] - 1
        )
# The whole product's and the second-order part's peaks at each place over the Gauss-Newton
# part's, as the profiles have them.
for name in ("second_order", "whole"):
    for place in places:
        values[f"both_{name}_{place}_relative"] = (
            values[f"both_{name}_{place}_peak"] / values[f"both_gauss_newton_{place}_peak"]
        )
# What the mirror image's change adds along the change inside, in the Gauss-Newton part, against
# what the change inside adds itself: how far the two places couple.
values["both_coupling_percent"] = 100 * (
    values["both_gauss_newton_inside_curvature"]
    / measured["parts"]["inside"]["gauss_newton_curvature"]
    - 1
)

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
