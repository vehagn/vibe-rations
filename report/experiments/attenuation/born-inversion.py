#!/usr/bin/env python3
"""Draws the models of the inversion against Born's solution for the report's section on
attenuation: the relative change of v_s on the plane through the target, for the truth, for
the inversion with the quality factors held and for the same data inverted by a model
without loss, from the arrays studies/analytic_inversion.rs leaves in the raw directory.

    python3 report/experiments/attenuation/born-inversion.py <raw directory> <data directory>
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
values = json.loads((data / "values.json").read_text())

# Each picture is a node a pixel, enlarged so that LaTeX doesn't blur it.
SCALE = 4


def rows(path: Path) -> list[list[float]]:
    (nz, nx), flat = reportlib.load_npy(path)
    return [list(flat[k * nx : (k + 1) * nx]) for k in range(nz)]


# A model's change is drawn as a model, in viridis, symmetric about no change. The truth and
# the inversion with Q share a scale; the model without loss needs one of its own, which the
# study chose from its largest change (values.json, in per cent).
for name, array, key in (
    ("truth", "truth", "picture_percent"),
    ("inversion", "free", "picture_percent"),
    ("mismatch", "mismatch_free", "mismatch_picture_percent"),
):
    top = values[key] / 100.0
    reportlib.write_png(data / f"{name}.png", rows(raw / f"{array}.npy"), -top, top, "viridis", SCALE)
