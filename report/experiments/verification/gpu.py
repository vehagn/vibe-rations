#!/usr/bin/env python3
"""Compares runs made on the CPU with the same runs made on a GPU, byte for byte.

    python3 report/experiments/verification/gpu.py configs <raw directory>
    python3 report/experiments/verification/gpu.py tests <raw directory> <data directory>
    python3 report/experiments/verification/gpu.py compare <raw directory> <data directory>

`configs` writes the tutorial's inversion (report/experiments/usage/inversion/) into the raw
directory with `reconstruct = false`: on a GPU the gradient runs replay checkpoints, so the
CPU's must too for the two to do the same arithmetic.

`tests` runs the library's tests that need a card, one at a time, with the variables set
that make a missing card a failure: the step, a gradient, the Born run with the Hessian's
products, and the Hessian between nodes, each against the CPU's bits. The command line
reaches no Hessian, so these tests are how the report shows it on a card. A line per test
goes into `tests.csv`. The test binary is `$VIBE_RATIONS_LIB_TESTS`, else what `cargo test
--release --lib --no-run` builds, else the newest one beside the `vibe-rations` on the PATH
(its `deps/`), for a host without cargo.

`compare` takes `<run>-cpu`, `<run>-cuda` and `<run>-opencl` for each run. Every file a run
writes is compared byte for byte except its summaries (`run.json`, `gradient.json`,
`inversion.json`), which record the device, the time taken and the memory held. Of those it
compares the numbers the solver computed: a gradient's misfit, and an inversion's misfit,
step and trials at every iteration. The arrays go into `hashes.csv`, a line per run into
`runs.csv`.
"""

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reportlib  # noqa: E402

SUMMARIES = {"run.json", "gradient.json", "inversion.json"}
TUTORIAL = Path(__file__).resolve().parents[1] / "usage" / "inversion"

# How `--gpu=<backend>` reaches the card, and what its device line must say: NVIDIA's OpenCL
# calls its version "OpenCL 3.0 CUDA", so "CUDA" alone tells nothing.
BACKENDS = ["cuda", "opencl"]


def backend_of(device: str) -> str:
    return "opencl" if "OpenCL" in device else "cuda" if "(CUDA," in device else "unknown"


# The library's tests that need a card, and what each compares with the CPU's bits.
CARD_TESTS = [
    ("cuda::tests::a_gpu_steps_as_the_solver_bit_for_bit", "cuda", "the time step"),
    ("cuda::tests::an_opencl_device_steps_as_the_solver_bit_for_bit", "opencl", "the time step"),
    ("cuda::tests::a_gpu_makes_the_solvers_gradient_bit_for_bit", "cuda", "a gradient"),
    (
        "cuda::tests::an_opencl_device_makes_the_solvers_gradient_bit_for_bit",
        "opencl",
        "a gradient",
    ),
    (
        "cuda::tests::a_gpu_rebuilds_the_solvers_gradient_bit_for_bit",
        "cuda",
        "a gradient rebuilt from the band",
    ),
    (
        "cuda::tests::an_opencl_device_rebuilds_the_solvers_gradient_bit_for_bit",
        "opencl",
        "a gradient rebuilt from the band",
    ),
    (
        "cuda::tests::a_gpu_makes_the_solvers_hessian_bit_for_bit",
        "cuda",
        "the Born run and a Hessian product",
    ),
    (
        "cuda::tests::an_opencl_device_makes_the_solvers_hessian_bit_for_bit",
        "opencl",
        "the Born run and a Hessian product",
    ),
    (
        "cuda::tests::a_gpu_makes_the_solvers_hessian_between_nodes_bit_for_bit",
        "cuda",
        "the Hessian between nodes",
    ),
    (
        "cuda::tests::an_opencl_device_makes_the_solvers_hessian_between_nodes_bit_for_bit",
        "opencl",
        "the Hessian between nodes",
    ),
]
# The variables that make a missing card fail those tests instead of passing them idly.
REQUIRED = {"VIBE_RATIONS_CUDA_REQUIRED": "1", "VIBE_RATIONS_OPENCL_REQUIRED": "1"}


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


def lists(binary: Path, test: str) -> bool:
    """Whether `binary` is a test binary that holds `test`."""
    try:
        out = subprocess.run([str(binary), "--list"], capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return False
    return f"{test}: test" in out.stdout


def lib_tests() -> Path:
    """The library's test binary: the one named, the one cargo builds, or the newest one
    beside the solver on the PATH."""
    first = CARD_TESTS[0][0]
    given = os.environ.get("VIBE_RATIONS_LIB_TESTS")
    if given:
        if not lists(Path(given), first):
            sys.exit(f"VIBE_RATIONS_LIB_TESTS={given} is not the library's test binary")
        return Path(given)
    if shutil.which("cargo"):
        built = subprocess.run(
            ["cargo", "test", "--release", "--lib", "--no-run", "--message-format=json"],
            capture_output=True,
            text=True,
        )
        if built.returncode != 0:
            sys.exit(f"cargo could not build the library's tests:\n{built.stderr}")
        for line in built.stdout.splitlines():
            try:
                message = json.loads(line)
            except ValueError:
                continue
            binary = message.get("executable")
            if binary and message.get("profile", {}).get("test") and lists(Path(binary), first):
                return Path(binary)
        sys.exit("cargo built no test binary that holds the card's tests")
    solver = shutil.which("vibe-rations")
    if solver:
        deps = Path(solver).resolve().parent / "deps"
        candidates = sorted(
            (p for p in deps.glob("vibe_rations-*") if p.is_file() and not p.suffix),
            key=lambda p: p.stat().st_mtime,
            reverse=True,
        )
        for binary in candidates:
            if os.access(binary, os.X_OK) and lists(binary, first):
                return binary
    sys.exit(
        "no test binary: build it with `cargo test --release --lib --no-run` and put the "
        "solver's directory on the PATH, or name it in VIBE_RATIONS_LIB_TESTS"
    )


def tests(raw: Path, data: Path) -> None:
    binary = lib_tests()
    raw.mkdir(parents=True, exist_ok=True)
    data.mkdir(parents=True, exist_ok=True)
    rows, log = [], []
    for name, backend, what in CARD_TESTS:
        run = subprocess.run(
            [str(binary), "--exact", name, "--test-threads", "1", "--nocapture"],
            capture_output=True,
            text=True,
            env={**os.environ, **REQUIRED},
        )
        log.append(f"== {name}\n{run.stdout}{run.stderr}")
        (raw / "tests.log").write_text("\n".join(log))
        short = name.rsplit("::", 1)[-1]
        # Each case a test runs says `<case> on <device>`, the device with its driver in
        # brackets. A test that finds the device unable to make the CPU's bits says so and
        # passes, skipped or held only close to them: neither is a pass here.
        devices = re.findall(r"^.+? on (.+ \((?:CUDA,|OpenCL ).*\))$", run.stderr, flags=re.M)
        if run.returncode != 0 or "test result: ok. 1 passed" not in run.stdout:
            sys.exit(f"{short} failed:\n{run.stdout}{run.stderr}")
        if "skipped" in run.stderr or not devices:
            sys.exit(f"{short} ran nothing on a card:\n{run.stderr}")
        if any(backend_of(d) != backend for d in devices):
            sys.exit(f"{short} ran on {sorted(set(devices))}, not through {backend}")
        if any("the CPU's arithmetic" not in d for d in devices):
            sys.exit(f"{short} ran on a device whose arithmetic is not the CPU's: {devices[0]}")
        rows.append([short, backend, what, len(devices), "yes"])
    reportlib.write_csv(data / "tests.csv", ["test", "backend", "compares", "cases", "passed"], rows)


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


def stepped_by(run: Path):
    """The device a run's summaries say stepped it, None for the CPU. A gradient's and an
    inversion's own summaries name it; the `run.json` beside a gradient's is of the traces
    it wrote."""
    for name in sorted(SUMMARIES):
        device = summary(run, name).get("device")
        if device:
            return device
    return None


def compare(raw: Path, data: Path) -> None:
    runs = sorted(p.name.removesuffix("-cpu") for p in raw.glob("*-cpu"))
    if not runs:
        sys.exit(f"no <run>-cpu directories in {raw}")
    hashes, lines = [], []
    values: dict = {}
    devices: dict = {b: set() for b in BACKENDS}
    alike = {b: True for b in BACKENDS}
    arrays = total = 0
    for run in runs:
        cpu = raw / f"{run}-cpu"
        names = files(cpu)
        kind = (
            "inversion"
            if (cpu / "inversion.json").exists()
            else "gradient"
            if (cpu / "gradient.json").exists()
            else "forward"
        )
        if stepped_by(cpu):
            sys.exit(f"{cpu}: its summary names a device: was the run made with --gpu?")
        numbers = computed(cpu)
        digests = {name: [digest(cpu / name)] for name in names}
        same = {}
        for backend in BACKENDS:
            gpu = raw / f"{run}-{backend}"
            if names != files(gpu):
                sys.exit(f"{run}: the runs wrote different files: {names} against {files(gpu)}")
            device = stepped_by(gpu)
            # A run records the device that stepped it. Without it the run was not made
            # with --gpu, and the comparison would be of the CPU with itself; with another
            # backend's it would be of that one.
            if not device:
                sys.exit(f"{gpu}: its summary names no device: was the run made with --gpu?")
            if backend_of(device) != backend:
                sys.exit(f"{gpu}: made on {device}, not through --gpu={backend}")
            devices[backend].add(device)
            same[backend] = numbers == computed(gpu)
            for name in names:
                theirs = digest(gpu / name)
                digests[name].append(theirs)
                same[backend] &= theirs == digests[name][0]
            alike[backend] &= same[backend]
        count = size = others = 0
        for name in names:
            if name.endswith(".npy"):
                ours = digests[name]
                identical = "yes" if len(set(ours)) == 1 else "no"
                hashes.append([run, name, *(d[:16] for d in ours), identical])
                count += 1
                size += (cpu / name).stat().st_size
            else:
                others += 1
        arrays += count
        total += size
        lines.append(
            [run, kind, count, size, others, len(numbers)]
            + ["yes" if same[b] else "no" for b in BACKENDS]
            + ["yes" if all(same.values()) else "no"]
        )
        info = summary(cpu, "run.json")
        key = run.replace("-", "_")
        if info:
            values[f"{key}_steps"] = info["steps"]
            values[f"{key}_nodes"] = info["points"][0] * info["points"][1] * info["points"][2]
        iterations = summary(cpu, "inversion.json").get("iterations")
        if iterations is not None:
            values[f"{key}_iterations"] = len(iterations)

    data.mkdir(parents=True, exist_ok=True)
    reportlib.write_csv(data / "hashes.csv", ["run", "file", "cpu", *BACKENDS, "identical"], hashes)
    reportlib.write_csv(
        data / "runs.csv",
        ["run", "kind", "arrays", "bytes", "others", "numbers", *BACKENDS, "identical"],
        lines,
    )
    identical = all(alike.values())
    values["identical"] = "identical" if identical else "different"
    for backend in BACKENDS:
        values[f"{backend}_identical"] = "identical" if alike[backend] else "different"
        values[f"{backend}_device"] = ", ".join(sorted(devices[backend]))
    values["device"] = ", ".join(sorted(set().union(*devices.values())))
    values["runs"] = len(runs)
    values["backends"] = len(BACKENDS)
    values["arrays"] = arrays
    values["comparisons"] = arrays * len(BACKENDS)
    values["megabytes"] = total / 1e6
    # What `tests` wrote, if it ran: how many of the library's tests passed on the card.
    table = data / "tests.csv"
    if table.exists():
        rows = [line.split(",") for line in table.read_text().splitlines()[1:]]
        values["tests"] = len(rows)
        values["tests_passed"] = sum(row[-1] == "yes" for row in rows)
        values["hessian_tests"] = sum("Hessian" in row[2] for row in rows)
    reportlib.write_values(data, values)
    if not identical:
        sys.exit("the CPU's and a GPU's results differ; see runs.csv and hashes.csv")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "configs":
        configs(Path(sys.argv[2]))
    elif len(sys.argv) == 4 and sys.argv[1] == "tests":
        tests(Path(sys.argv[2]), Path(sys.argv[3]))
    elif len(sys.argv) == 4 and sys.argv[1] == "compare":
        compare(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        sys.exit(__doc__)
