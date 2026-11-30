#!/usr/bin/env python3
"""Compares runs made on the CPU with the same runs made on a GPU, byte for byte.

    python3 report/experiments/verification/gpu.py configs <raw directory>
    python3 report/experiments/verification/gpu.py compare <raw directory> <data directory>

`configs` writes the tutorial's inversion (report/experiments/usage/inversion/) into the raw
directory with `reconstruct = false`: on a GPU the gradient runs replay checkpoints, so the
CPU's must too for the two to do the same arithmetic.

`compare` takes `<run>-cpu` and `<run>-gpu` for each run. Every file a run writes is compared
byte for byte except its summaries (`run.json`, `gradient.json`, `inversion.json`), which
record the device, the time taken and the memory held. Of those it compares the numbers the
solver computed: a gradient's misfit, and an inversion's misfit, step and trials at every
iteration. The arrays go into `hashes.csv`, a line per run into `runs.csv`.
"""

import hashlib
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

SUMMARIES = {"run.json", "gradient.json", "inversion.json"}
TUTORIAL = Path(__file__).resolve().parents[1] / "usage" / "inversion"


def configs(raw: Path) -> None:
    raw.mkdir(parents=True, exist_ok=True)
    (raw / "truth.toml").write_text((TUTORIAL / "truth.toml").read_text())
    start = (TUTORIAL / "start.toml").read_text()
    if start.count("\n[inversion]\n") != 1 or "reconstruct" in start:
        sys.exit("the tutorial's start.toml has changed: expected one [inversion] table "
                 "that leaves `reconstruct` unset")
    (raw / "start.toml").write_text(
        start.replace("\n[inversion]\n", "\n[inversion]\nreconstruct = false\n")
    )


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def files(run: Path) -> list[str]:
    return sorted(
        p.relative_to(run).as_posix()
        for p in run.rglob("*")
        if p.is_file() and p.name not in SUMMARIES
    )


def summary(run: Path, name: str) -> dict:
    path = run / name
    return json.loads(path.read_text()) if path.exists() else {}


def computed(run: Path) -> list:
    """The numbers of a run's summaries that the solver computed, in a fixed order."""
    numbers = []
    gradient = summary(run, "gradient.json")
    if gradient:
        numbers.append(gradient["misfit"])
    for it in summary(run, "inversion.json").get("iterations", []):
        numbers += [it["misfit"], it["step"], it["trials"], it["largest_change"]]
    return numbers


def compare(raw: Path, data: Path) -> None:
    runs = sorted(p.name.removesuffix("-cpu") for p in raw.glob("*-cpu"))
    if not runs:
        sys.exit(f"no <run>-cpu directories in {raw}")
    hashes, lines = [], []
    values: dict = {}
    identical = True
    devices = set()
    arrays = total = 0
    for run in runs:
        cpu, gpu = raw / f"{run}-cpu", raw / f"{run}-gpu"
        names = files(cpu)
        if names != files(gpu):
            sys.exit(f"{run}: the two runs wrote different files: {names} against {files(gpu)}")
        device = summary(gpu, "run.json").get("device") or summary(gpu, "inversion.json").get(
            "device"
        )
        kind = (
            "inversion"
            if (cpu / "inversion.json").exists()
            else "gradient"
            if (cpu / "gradient.json").exists()
            else "forward"
        )
        # A forward run and an inversion record the device that stepped them. Without it the
        # run was not made with --gpu, and the comparison would be of the CPU with itself.
        if kind != "gradient" and not device:
            sys.exit(f"{gpu}: its summary names no device: was the run made with --gpu?")
        if summary(cpu, "run.json").get("device") or summary(cpu, "inversion.json").get("device"):
            sys.exit(f"{cpu}: its summary names a device: was the run made with --gpu?")
        if device:
            devices.add(device)
        same = True
        count = size = others = 0
        for name in names:
            a, b = digest(cpu / name), digest(gpu / name)
            same &= a == b
            if name.endswith(".npy"):
                hashes.append([run, name, a[:16], b[:16], "yes" if a == b else "no"])
                count += 1
                size += (cpu / name).stat().st_size
            else:
                others += 1
        numbers, theirs = computed(cpu), computed(gpu)
        same &= numbers == theirs
        identical &= same
        arrays += count
        total += size
        lines.append([run, kind, count, size, others, len(numbers), "yes" if same else "no"])
        info = summary(cpu, "run.json")
        key = run.replace("-", "_")
        if info:
            values[f"{key}_steps"] = info["steps"]
            values[f"{key}_nodes"] = info["points"][0] * info["points"][1] * info["points"][2]
        iterations = summary(cpu, "inversion.json").get("iterations")
        if iterations is not None:
            values[f"{key}_iterations"] = len(iterations)

    data.mkdir(parents=True, exist_ok=True)
    reportlib.write_csv(data / "hashes.csv", ["run", "file", "cpu", "gpu", "identical"], hashes)
    reportlib.write_csv(
        data / "runs.csv",
        ["run", "kind", "arrays", "bytes", "others", "numbers", "identical"],
        lines,
    )
    values["identical"] = "identical" if identical else "different"
    values["device"] = ", ".join(sorted(devices))
    values["runs"] = len(runs)
    values["arrays"] = arrays
    values["megabytes"] = total / 1e6
    reportlib.write_values(data, values)
    if not identical:
        sys.exit("the CPU's and the GPU's results differ; see runs.csv and hashes.csv")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "configs":
        configs(Path(sys.argv[2]))
    elif len(sys.argv) == 4 and sys.argv[1] == "compare":
        compare(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
