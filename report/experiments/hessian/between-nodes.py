#!/usr/bin/env python3
"""Reduces the Hessian between the nodes of a column (studies/hessian_matrix.rs) to what the
report shows: the matrix's two parts as pictures, its diagonal against the gradient, the
curvature along the disc's whole change, how far the matrix moves with the grid, the
wavelet and the walls, and the 3D survey's Born traces against a point scatterer's.

    python3 report/experiments/hessian/between-nodes.py <the runs' directory> <data directory>

The test writes every matrix in vp, vs, rho order, a parameter's nodes together; row: the
gradient's parameter and node, column: the changed one's; per m/s or kg/m^3. Entries of
grids with different spacings are compared as densities: a node's unit change stands for a
cell of area h^2 and the misfit sums samples dt apart, so g dt/h^2, X_ab dt/h^4 between
different nodes, and X_aa dt/h^2 for a node with itself are what a finer grid reproduces.
"""

import array
import math
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
data.mkdir(parents=True, exist_ok=True)

# The survey (studies/hessian_matrix.rs): its start, box, disc and wavelet.
VP, VS, RHO = 1500.0, 1000.0, 1000.0
PARAMETERS = ("vp", "vs", "rho")


def f64(path: Path) -> list[float]:
    values = array.array("d")
    values.frombytes(path.read_bytes())
    if sys.byteorder != "little":
        values.byteswap()
    return list(values)


class Block:
    """A case's matrices and gradient on its column, and its gathers."""

    def __init__(self, case: str):
        d = raw / case / "block"
        self.depths = f64(d / "depths.f64")
        self.n = n = len(self.depths)
        self.side = 3 * n
        self.hessian = f64(d / "hessian.f64")
        self.gauss_newton = f64(d / "gauss_newton.f64")
        self.scattered = f64(d / "scattered.f64")
        self.local = f64(d / "local.f64")
        self.second = [h - g for h, g in zip(self.hessian, self.gauss_newton)]
        self.gradient = f64(d / "gradient.f64")
        times = f64(d / "times.f64")
        self.dt = times[1] - times[0]
        self.h = None  # a trial's grid spacing, set where it is compared
        (self.receivers, self.samples), start = reportlib.load_npy(d / "start.npy")
        _, observed = reportlib.load_npy(d / "observed.npy")
        self.misfit = 0.5 * sum((a - b) ** 2 for a, b in zip(start, observed)) * self.dt
        self.start, self.observed = start, observed
        self.dir = d

    def at(self, m, row: int, col: int) -> float:
        return m[row * self.side + col]

    def node(self, index: int) -> int:
        return index % self.n

    def entries(self, m, keep=lambda a, b: True):
        """The entries whose rows and columns' nodes pass `keep` (indices along the column)."""
        side, n = self.side, self.n
        return [
            m[r * side + c] for r in range(side) for c in range(side) if keep(r % n, c % n)
        ]


def norm(values) -> float:
    return math.sqrt(sum(v * v for v in values))


def relative(x, ref) -> float:
    return norm([a - b for a, b in zip(x, ref)]) / norm(ref)


def cosine(x, y) -> float:
    return sum(a * b for a, b in zip(x, y)) / (norm(x) * norm(y))


values = {
    "box": 1000.0,
    "vp": VP,
    "vs": VS,
    "rho": RHO,
    "minus_three_over_vp_e3": -3e3 / VP,
    "one_over_vp_e3": 1e3 / VP,
}

# --- The matrix with absorbing layers and over a floor --------------------------------------
plain = Block("column-2d-long")
floor = Block("column-2d-floor")
spacing = plain.depths[1] - plain.depths[0]
deep_from = 100.0
deep = lambda a, b: plain.depths[a] >= deep_from and plain.depths[b] >= deep_from  # noqa: E731
same = lambda a, b: a == b  # noqa: E731
values |= {
    "spacing": spacing,
    "nodes": plain.n,
    "columns": plain.side,
    "column_from": plain.depths[0],
    "column_to": plain.depths[-1],
    "deep_from": deep_from,
    "steps": plain.samples,
    "dt_ms": plain.dt * 1e3,
    "duration": plain.samples * plain.dt,
    "floor_duration": floor.samples * floor.dt,
    "receivers": plain.receivers,
}
for name, b in (("plain", plain), ("floor", floor)):
    s_deep = b.entries(b.second, deep)
    g_deep = b.entries(b.gauss_newton, deep)
    values[f"{name}_second_over_gauss_newton"] = norm(s_deep) / norm(g_deep)
    # The share of the second-order part at a node with itself, every pair of parameters.
    on_node = b.entries(b.second, lambda a, c: deep(a, c) and a == c)
    values[f"{name}_second_on_node_share"] = norm(on_node) / norm(s_deep)
    values[f"{name}_misfit"] = b.misfit
values["floor_over_plain_misfit"] = floor.misfit / plain.misfit
values["floor_over_plain_second"] = (
    values["floor_second_over_gauss_newton"] / values["plain_second_over_gauss_newton"]
)

# The parameters' coupling at the disc's centre, in the Gauss-Newton part: its 3 x 3 block
# there as correlations, the cosines between the node's Born gathers.
centre = min(range(plain.n), key=lambda a: abs(plain.depths[a] - 500.0))
values["coupling_depth"] = plain.depths[centre]
for name, b in (("plain", plain), ("floor", floor)):
    for (p, q) in ((0, 1), (0, 2), (1, 2)):
        a, c = p * b.n + centre, q * b.n + centre
        values[f"{name}_coupling_{PARAMETERS[p]}_{PARAMETERS[q]}"] = b.at(
            b.gauss_newton, a, c
        ) / math.sqrt(b.at(b.gauss_newton, a, a) * b.at(b.gauss_newton, c, c))

# The matrices' pictures, between `deep_from` and `picture_to`, clear of the floor. Entries
# are in relative changes (each unknown times the start's value), and the Gauss-Newton part's
# fall by orders of magnitude with depth, so each is divided by d_a d_b, where d_a^2 is the
# largest of the node's three Gauss-Newton diagonal entries: the Gauss-Newton part then lies
# within +-1, and the second-order part is on its scale, multiplied by a round factor to fill
# the colours.
picture_to = 900.0
values["picture_to"] = picture_to
start_values = (VP, VS, RHO)


def picture(b: Block, m, name: str) -> float:
    keep = [a for a in range(b.n) if deep_from <= b.depths[a] <= picture_to]
    d = {
        a: math.sqrt(max(b.at(b.gauss_newton, p * b.n + a, p * b.n + a) * start_values[p] ** 2 for p in range(3)))
        for a in keep
    }
    rows = [(p, a) for p in range(3) for a in keep]
    grid = [
        [b.at(m, p * b.n + a, q * b.n + c) * start_values[p] * start_values[q] / (d[a] * d[c]) for q, c in rows]
        for p, a in rows
    ]
    largest = max(abs(v) for row in grid for v in row)
    # The largest of 1, 2 and 5 times a power of ten that keeps every entry within +-1.
    exponent = math.floor(-math.log10(largest))
    factor = max(f * 10.0**e for e in (exponent - 1, exponent) for f in (1, 2, 5) if f * 10.0**e * largest <= 1 + 1e-9)
    # Colours follow the square root of the size, with its sign, so that the band's smaller
    # entries show beside the diagonal's. The entries are signed, so the map is the diverging
    # one, white at zero.
    reportlib.write_png(
        data / f"{name}.png",
        [[math.copysign(math.sqrt(abs(factor * v)), v) for v in row] for row in grid],
        -1.0,
        1.0,
        "diverging",
        3,
    )
    values["picture_nodes"] = len(keep)
    values[f"{name.replace('-', '_')}_largest"] = largest
    values[f"{name.replace('-', '_')}_factor"] = factor
    return largest


picture(plain, plain.gauss_newton, "plain-gauss-newton")
picture(plain, plain.second, "plain-second")
picture(floor, floor.gauss_newton, "floor-gauss-newton")
picture(floor, floor.second, "floor-second")

# --- The diagonal: a node's own change screening itself -------------------------------------
# vp's diagonal of the second-order part against -3 g / vp, and of the local part against
# g / vp, down the column from `deep_from`.
for name, b in (("plain", plain), ("floor", floor)):
    keep = [a for a in range(b.n) if b.depths[a] >= deep_from]
    s = [b.at(b.second, a, a) for a in keep]
    local = [b.at(b.local, a, a) for a in keep]
    g = [b.gradient[a] for a in keep]
    top = max(abs(v) for v in s)
    reportlib.write_csv(
        data / f"{name}-diagonal.csv",
        ["z", "second", "minus_three_g_over_vp"],
        ([b.depths[a], v / top, -3 * gg / VP / top] for a, v, gg in zip(keep, s, g)),
    )
    values[f"{name}_diagonal_slope_e3"] = 1e3 * sum(a * c for a, c in zip(s, g)) / sum(
        c * c for c in g
    )
    values[f"{name}_local_slope_e3"] = 1e3 * sum(a * c for a, c in zip(local, g)) / sum(
        c * c for c in g
    )
    values[f"{name}_diagonal_fit"] = relative(s, [-3 * c / VP for c in g])

# --- Along the disc's whole change -----------------------------------------------------------
# For the change from the start to the model the data came from: the slope, the two
# curvatures, the minimum of each quadratic model, and where the measured misfit is least.
for name, case in (("plain", "column-2d-long"), ("floor", "column-2d-floor")):
    for part in ("all",):
        v = f64(raw / case / "towards" / f"{part}.f64")
        slope, curvature, gauss_newton = v[:3]
        count = (len(v) - 3) // 2
        steps, misfits = v[3 : 3 + count], v[3 + count :]
        least = min(range(count), key=lambda i: misfits[i])
        # A parabola through the least sample and its neighbours.
        i = min(max(least, 1), count - 2)
        (a, b, c), (fa, fb, fc) = steps[i - 1 : i + 2], misfits[i - 1 : i + 2]
        bend = fa - 2 * fb + fc
        at = b - 0.5 * (c - a) / 2 * (fc - fa) / bend if bend > 0 else steps[least]
        values |= {
            f"{name}_towards_slope": slope,
            f"{name}_towards_curvature": curvature,
            f"{name}_towards_gauss_newton": gauss_newton,
            f"{name}_towards_gauss_newton_minimum": -slope / gauss_newton,
            f"{name}_towards_curvature_negative": curvature < 0,
            f"{name}_towards_measured_minimum": at,
            f"{name}_towards_start_misfit": misfits[steps.index(0.0)],
        }
        if curvature > 0:
            values[f"{name}_towards_newton_minimum"] = -slope / curvature
        reportlib.write_csv(
            data / f"{name}-towards.csv",
            ["step", "misfit", "gauss_newton", "newton"],
            (
                [
                    t,
                    m / misfits[steps.index(0.0)],
                    1 + (slope * t + 0.5 * gauss_newton * t * t) / misfits[steps.index(0.0)],
                    1 + (slope * t + 0.5 * curvature * t * t) / misfits[steps.index(0.0)],
                ]
                for t, m in zip(steps, misfits)
            ),
        )

# --- What moves the matrix -------------------------------------------------------------------
TRIALS = {
    "h20": 20.0,
    "h10": 10.0,
    "h5": 5.0,
    "h2.5": 2.5,
    "f32-h10": 10.0,
    "f32-h5": 5.0,
    "f32-h2.5": 2.5,
    "box": 10.0,
    "box-walls1": 10.0,
    "box-walls3": 10.0,
}
trials = {}
for name, h in TRIALS.items():
    t = Block(f"trials/{name}")
    t.h = h
    trials[name] = t


def compare(t: Block, ref: Block) -> dict:
    """How far `t`'s densities are from `ref`'s, feature by feature."""
    assert t.n == ref.n and t.depths == ref.depths, "the trials share their column"
    apart = lambda a, b: abs(a - b) >= 2  # noqa: E731
    pairs = lambda b, m: [x * b.dt / b.h**4 for x in m]  # noqa: E731
    gradient = lambda b: [x * b.dt / b.h**2 for x in b.gradient]  # noqa: E731
    s_t, s_ref = t.entries(t.second, apart), ref.entries(ref.second, apart)
    return {
        "gradient": relative(gradient(t), gradient(ref)),
        "gauss_newton": relative(pairs(t, t.gauss_newton), pairs(ref, ref.gauss_newton)),
        "second_apart": relative(pairs(t, s_t), pairs(ref, s_ref)),
        "second_apart_cosine": cosine(s_t, s_ref),
        "misfit": t.misfit / ref.misfit,
    }


rows_out = []
for key, name, ref in [
    ("h20", "h20", "h2.5"),
    ("h10", "h10", "h2.5"),
    ("h5", "h5", "h2.5"),
    ("f32_h10", "f32-h10", "f32-h2.5"),
    ("f32_h5", "f32-h5", "f32-h2.5"),
    ("walls1", "box-walls1", "box"),
    ("walls3", "box-walls3", "box"),
]:
    c = compare(trials[name], trials[ref])
    for feature, value in c.items():
        values[f"trial_{key}_{feature}"] = value
    rows_out.append([key] + [c[k] for k in ("gradient", "gauss_newton", "second_apart", "second_apart_cosine", "misfit")])
reportlib.write_csv(
    data / "trials.csv",
    ["trial", "gradient", "gauss_newton", "second_apart", "second_apart_cosine", "misfit_ratio"],
    rows_out,
)
values["trial_column_from"] = trials["h10"].depths[0]
values["trial_column_to"] = trials["h10"].depths[-1]
values["trial_column_step"] = trials["h10"].depths[1] - trials["h10"].depths[0]
values["trial_nodes"] = trials["h10"].n
values["trial_duration"] = trials["h10"].samples * trials["h10"].dt
values["box_duration"] = trials["box"].samples * trials["box"].dt

# The diagonal on each grid: its slope on the gradient for vp, and how it grows against the
# Gauss-Newton part's diagonal.
for name in ("h20", "h10", "h5", "h2.5"):
    t = trials[name]
    s = [t.at(t.second, a, a) for a in range(t.n)]
    g = t.gradient[: t.n]
    d = [t.at(t.gauss_newton, a, a) for a in range(t.n)]
    key = name.replace(".", "_")
    values[f"self_{key}_slope_e3"] = 1e3 * sum(a * c for a, c in zip(s, g)) / sum(c * c for c in g)
    values[f"self_{key}_over_gauss_newton"] = statistics.median(abs(a) / b for a, b in zip(s, d))
values["self_growth_h20_to_h2_5"] = values["self_h2_5_over_gauss_newton"] / values["self_h20_over_gauss_newton"]

# The largest residual against the direct wave's peak 200 m from the source: the receivers
# are 10 m apart across the box, and the source is above its middle.


def residual_over_direct(b: Block) -> float:
    r = [a - c for a, c in zip(b.start, b.observed)]
    at = b.receivers // 2 + 20
    direct = b.start[at * b.samples : (at + 1) * b.samples]
    return max(abs(v) for v in r) / max(abs(v) for v in direct)


for name in ("f32-h10", "f32-h5", "f32-h2.5", "h10", "h2.5"):
    values[f"residual_{name.replace('-', '_').replace('.', '_')}"] = residual_over_direct(trials[name])
values["residual_f32_h10_over_h2_5"] = values["residual_f32_h10"] / values["residual_f32_h2_5"]

# --- 3D: against a point scatterer's closed form --------------------------------------------
# From `closed_from` down, five nodes or more below the source and the receivers: nearer them
# the point scatterer's field changes faster than the coarse grid can hold.
closed_from = 140.0
c3 = raw / "coarse" / "block"
born = f64(c3 / "born_misfit.f64")
depths3 = f64(c3 / "depths.f64")
n3 = len(depths3)
first = next(i for i, z in enumerate(depths3) if z >= closed_from)
for p, name in enumerate(PARAMETERS):
    part = born[p * n3 + first : (p + 1) * n3]
    values[f"coarse_born_{name}_median_percent"] = 100 * statistics.median(part)
    values[f"coarse_born_{name}_worst_percent"] = 100 * max(part)
gn, exact = f64(c3 / "gauss_newton.f64"), f64(c3 / "gauss_newton_exact.f64")
side3 = 3 * n3
keep = [p * n3 + i for p in range(3) for i in range(first, n3)]
num = sum((gn[r * side3 + c] - exact[r * side3 + c]) ** 2 for r in keep for c in keep)
den = sum(exact[r * side3 + c] ** 2 for r in keep for c in keep)
values |= {
    "coarse_gauss_newton_percent": 100 * math.sqrt(num / den),
    "coarse_closed_from": depths3[first],
    "coarse_column_to": depths3[-1],
    "coarse_spacing": depths3[1] - depths3[0],
}
forward2 = [v for v in f64(plain.dir / "forward_misfit.f64") if math.isfinite(v)]
values["plain_forward_worst_percent"] = 100 * max(forward2)
values["plain_forward_median_percent"] = 100 * statistics.median(forward2)

# The fractions the text shows in per cent, as `<key>_pct`.
for key in [k for k in values if k.startswith("trial_") and k.endswith(("_gradient", "_gauss_newton", "_second_apart"))] + [
    "plain_second_over_gauss_newton",
    "plain_second_on_node_share",
]:
    values[f"{key}_pct"] = 100 * values[key]

reportlib.write_values(data, values)
