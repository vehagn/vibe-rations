#!/usr/bin/env python3
"""The memory of a run, a gradient and a card's gradient on grids the size of the whole
Marmousi2 model, from the solver's own plan, and what a split into slabs would send across
each cut a step.

    python3 report/experiments/large/memory.py <data directory> <raw directory>

Each grid is examples/marmousi2/whole.toml's box, 17 x 5 x 3.5 km with 16 nodes of absorbing
layers, one shot and its 641 receivers, at a spacing of 50, 25, 12.5 or 6.25 m, with the
time step scaled with the spacing. A layered model stands in for the model files, which
change nothing in the plan but the time step, given here. `vibe-rations plan --json` plans
each without allocating anything.

Writes `memory.csv` (one row a grid: nodes, steps, and the bytes of each way of running it),
`card-rebuilt.csv` (a card's rebuilt gradient, where the solver plans one),
`parts.csv` (the gradient's memory at 25 m by part, replayed and rebuilt), `halo.csv` (the
bytes a cut sends each way a step, and how long they take on three links against a card's
step) and `values.json`.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

GIB = 2**30

# The box of examples/marmousi2/whole.toml and its time step at 25 m.
EXTENT = (17000.0, 5000.0, 3500.0)
DT_AT_25 = 0.002
SPACINGS = (50.0, 25.0, 12.5, 6.25)

# A card's speed and three links, to turn the halo's bytes into time. The card is gauss's
# GTX 1080, which steps 446-664 million cells a second by model (the research log, "The time
# step on a GPU"): we take the middle. The gigabit link is what ssh carried between gauss
# and noether (the log, "Shots spread over workers and machines"); the other two are line
# rates, 10 Gbit/s Ethernet and a Slingshot NIC of 200 Gbit/s.
CARD = 550e6
LINKS = {"gigabit": 100e6, "ten_gigabit": 1.25e9, "slingshot": 25e9}

CONFIG = """[grid]
points = [{nx}, {ny}, {nz}]
spacing = {h}
[time]
duration = 3.5
dt = {dt}
[boundary]
pml_width = 16
pml_vp_max = 4700.0
[scheme]
order = 8
[[model.layer]]
top = 0.0
vp = 1500.0
vs = 0.0
rho = 1000.0
[[model.layer]]
top = 450.0
vp = 2500.0
vs = 600.0
rho = 2000.0
[[model.layer]]
top = 1500.0
vp = 4500.0
vs = 2500.0
rho = 2400.0
[[source]]
position = [500.0, 2500.0, 50.0]
explosion = 1e12
wavelet = {{ kind = "ricker", frequency = 1.2 }}
[receivers]
components = ["vx", "vz"]
[[receivers.line]]
from = [500.0, 2500.0, 475.0]
to = [16500.0, 2500.0, 475.0]
count = 641
"""


def label(h: float) -> str:
    return f"{h:g}".replace(".", "_")


def group(what: str) -> str:
    """The part of a gradient's memory that an item of the plan belongs to."""
    if what.startswith(("wavefield", "material", "model", "absorbing", "sources", "traces")):
        return "run"
    if what.startswith("the adjoint"):
        return "adjoint"
    if what.startswith("checkpoints"):
        return "checkpoints"
    if what.startswith("a replayed segment"):
        return "segment"
    if "band" in what or what.startswith("the velocities after"):
        return "band"
    return "sums"


data = Path(sys.argv[1])
raw = Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)
raw.mkdir(parents=True, exist_ok=True)

rows, plans = [], {}
for h in SPACINGS:
    points = [round(e / h) + 1 for e in EXTENT]
    config = raw / f"grid-{label(h)}.toml"
    config.write_text(CONFIG.format(
        nx=points[0], ny=points[1], nz=points[2], h=h, dt=DT_AT_25 * h / 25.0))
    plan = json.loads(subprocess.run(
        ["vibe-rations", "plan", "--json", str(config)],
        check=True, capture_output=True, text=True).stdout)
    plans[h] = plan
    m = plan["memory"]
    g = m["gradient"]
    rows.append([
        h, plan["nodes"]["padded"], plan["steps"],
        m["run"]["peak"] / GIB,
        g["checkpoints"]["peak"] / GIB,
        g["reconstruct"]["peak"] / GIB,
        g["surface"]["peak"] / GIB,
        m["gpu_device"] / GIB,
        g["gpu_device"] / GIB,
    ])
reportlib.write_csv(data / "memory.csv",
                    ["spacing", "nodes", "steps", "run", "replayed", "rebuilt", "surface",
                     "card_run", "card_gradient"], rows)
# A gradient rebuilt from the band on a card, where the solver plans one (`gradient --gpu
# --reconstruct`): its own file, so the figure draws it only when it is there.
if all("gpu_reconstruct_device" in plans[h]["memory"]["gradient"] for h in SPACINGS):
    reportlib.write_csv(
        data / "card-rebuilt.csv", ["spacing", "nodes", "card_rebuilt"],
        [[h, plans[h]["nodes"]["padded"],
          plans[h]["memory"]["gradient"]["gpu_reconstruct_device"] / GIB] for h in SPACINGS])

# The gradient at 25 m, part by part, replayed and rebuilt.
values = {}
at25 = plans[25.0]["memory"]["gradient"]
parts = {}
for way in ("checkpoints", "reconstruct"):
    sums = {}
    for part in at25[way]["parts"]:
        key = group(part["what"])
        sums[key] = sums.get(key, 0) + part["bytes"]
    parts[way] = sums
    for part in at25[way]["parts"]:
        what = part["what"]
        # "checkpoints: 24, every 73 steps, ..." or "checkpoints: 7, at the starts of
        # segments of 219 steps, ..."; "the band around the layers for 219 steps, 7643640
        # values a step".
        if m := re.match(r"checkpoints: (\d+), .*?(\d+) steps", what):
            values[f"{way}_checkpoints"] = int(m[1])
            values[f"{way}_every"] = int(m[2])
        if m := re.search(r"(\d+) values a step", what):
            values["band_values_per_step"] = int(m[1])
            values["band_mb_per_step"] = 4 * int(m[1]) / 1e6
            values["band_whole_run_gib"] = 4 * int(m[1]) * plans[25.0]["steps"] / GIB
order = ["run", "adjoint", "checkpoints", "segment", "band", "sums"]
reportlib.write_csv(data / "parts.csv", ["part", "replayed", "rebuilt"],
                    [[p, parts["checkpoints"].get(p, 0) / GIB,
                      parts["reconstruct"].get(p, 0) / GIB] for p in order])

# A cut across x, the box's longest axis, has the fewest nodes. Each step sends, across it,
# every field that is differentiated along x: three velocities and three stresses. A
# staggered stencil of half-length L reads L planes on one side of a field's own plane and
# L - 1 on the other, so the two slabs need 2L - 1 planes of each between them. The
# solver's split (`run --slabs`, in review) sends L each way, which is simpler: L planes of
# six fields in single precision, each way.
halo_rows = []
for h in SPACINGS:
    plan = plans[h]
    L = plan["nodes"]["halo"]
    nx, ny, nz = (p + 2 * L for p in plan["points"])
    cut = ny * nz
    each_way = 6 * L * 4 * cut
    step = plan["nodes"]["interior"] / 2 / CARD
    row = [h, cut, each_way / 1e6, step * 1e3]
    for name, rate in LINKS.items():
        row.append(each_way / rate * 1e3)
    halo_rows.append(row)
    key = label(h)
    values[f"halo_cut_nodes_{key}"] = cut
    values[f"halo_mb_{key}"] = each_way / 1e6
    values[f"half_step_ms_{key}"] = step * 1e3
    for name, rate in LINKS.items():
        halo = each_way / rate
        values[f"halo_ms_{name}_{key}"] = halo * 1e3
        # Two cards against one, with the swap hidden behind the update or after it.
        values[f"speedup_{name}_hidden_{key}"] = 2 * step / max(step, halo)
        values[f"speedup_{name}_after_{key}"] = 2 * step / (step + halo)
    # The speed above which a card would step its half faster than Slingshot carries the
    # halo, in billions of cells a second.
    values[f"slingshot_breakeven_gcells_{key}"] = (
        plan["nodes"]["interior"] / 2 / (each_way / LINKS["slingshot"]) / 1e9)
reportlib.write_csv(data / "halo.csv",
                    ["spacing", "cut_nodes", "mb_each_way", "half_step_ms",
                     *[f"{name}_ms" for name in LINKS]], halo_rows)

L = plans[25.0]["nodes"]["halo"]
values["order"] = plans[25.0]["order"]
values["halo_planes"] = L
values["halo_planes_least"] = 2 * L - 1
values["halo_bytes_per_node"] = 6 * L * 4
values["halo_bytes_least"] = 6 * (2 * L - 1) * 4 / 2
values["card_gcells"] = CARD / 1e9
values["state_mb_25"] = 9 * 4 * plans[25.0]["nodes"]["padded"] / 1e6
for name, rate in LINKS.items():
    values[f"link_{name}_mb"] = rate / 1e6
for row in rows:
    key = label(row[0])
    for name, value in zip(["nodes", "steps", "run", "replayed", "rebuilt", "surface",
                            "card_run", "card_gradient"], row[1:]):
        values[f"{name}_{key}"] = value
    values[f"replayed_over_run_{key}"] = row[4] / row[3]
    values[f"rebuilt_over_replayed_{key}"] = row[5] / row[4]
    values[f"bytes_per_node_run_{key}"] = row[3] * GIB / row[1]
    values[f"bytes_per_node_card_gradient_{key}"] = row[8] * GIB / row[1]
    card_rebuilt = plans[row[0]]["memory"]["gradient"].get("gpu_reconstruct_device")
    if card_rebuilt is not None:
        values[f"card_rebuilt_{key}"] = card_rebuilt / GIB
for way, sums in parts.items():
    for part, b in sums.items():
        values[f"part_{way}_{part}"] = b / GIB
reportlib.write_values(data, values)
