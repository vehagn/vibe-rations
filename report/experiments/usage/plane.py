#!/usr/bin/env python3
"""Reduces the tutorial's 2D run: the vertical velocity above the source from the line
explosion (the 2D run) and from the point explosion (the 3D run), each against its own peak,
and the two runs' sizes.

    python3 report/experiments/usage/plane.py <the runs' directory> <data directory>
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

raw, data = Path(sys.argv[1]), Path(sys.argv[2])
values = {}
for name in ("line", "point"):
    run = raw / name
    facts = json.loads((run / "run.json").read_text())
    positions = [
        float(row.split(",")[1]) for row in (run / "receivers.csv").read_text().splitlines()[1:]
    ]
    receiver = positions.index(facts["sources"][0]["position"][0])
    _, time = reportlib.load_npy(run / "time.npy")
    (_, samples), vz = reportlib.load_npy(run / "vz.npy")
    trace = vz[receiver * samples : (receiver + 1) * samples]
    peak, at_peak = max((abs(v), i) for i, v in enumerate(trace))
    keep = reportlib.thin(samples, 300)
    reportlib.write_csv(data / f"{name}.csv", ["t", "vz"], ([time[i], trace[i] / peak] for i in keep))
    values |= {
        f"{name}_steps": facts["steps"],
        f"{name}_dt_ms": facts["dt"] * 1e3,
        f"{name}_nodes": facts["points"][0] * facts["points"][1] * facts["points"][2],
        f"{name}_memory_mib": facts["memory_bytes"] / 2**20,
        f"{name}_peak": peak,
        f"{name}_peak_time_ms": time[at_peak] * 1e3,
        # What is left of the trace at the end of the record, against its peak.
        f"{name}_tail_percent": 100 * abs(trace[-1]) / peak,
    }
values["dt_ratio"] = values["line_dt_ms"] / values["point_dt_ms"]
values["peak_delay_ms"] = values["line_peak_time_ms"] - values["point_peak_time_ms"]
reportlib.write_values(data, values)
