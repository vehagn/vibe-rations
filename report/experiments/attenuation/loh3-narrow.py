#!/usr/bin/env python3
"""LOH.3 with the moment rate the test defines, a Gaussian of spread 0.05 s where
examples/loh3.toml has 0.06 s, against the organisers' reference: the runs to set beside the
misfits that codes of the validation exercise published for this test, which used the
test's own source on 100 m grids (Kristeková et al. 2006).

    python3 report/experiments/attenuation/loh3-narrow.py run <raw> <variant>
    python3 report/experiments/attenuation/loh3-narrow.py reduce <raw> <data> <variant>...

The runs and their reduction are report/experiments/attenuation/loh3.py's, with the
wavelet's line of the example swapped as report/experiments/benchmarks/loh1.py swaps LOH.1's.
"""

import math
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import loh3  # noqa: E402

# The spread (s) of the test's moment rate, centred six spreads after the start.
SPREAD = 0.05
VARIANTS = {
    "n100": {"spacing": 100.0, "label": "100 m: spread 0.05 s"},
    "n50": {"spacing": 50.0, "label": "50 m: spread 0.05 s"},
}


def configuration(name: str) -> str:
    """loh3.py's configuration of the same grid with the test's moment rate."""
    frequency = 1 / (math.pi * SPREAD * math.sqrt(2))
    text, found = re.subn(
        r"^wavelet = .*$",
        f'wavelet = {{ kind = "gaussian", frequency = {frequency:.6f}, delay = {round(6 * SPREAD, 6)} }}',
        grids(name),
        flags=re.MULTILINE,
    )
    assert found == 1, f"{found} wavelets in {loh3.EXAMPLE}"
    return text


if __name__ == "__main__":
    loh3.VARIANTS.update(VARIANTS)
    grids, loh3.configuration = loh3.configuration, configuration
    if len(sys.argv) == 4 and sys.argv[1] == "run" and sys.argv[3] in VARIANTS:
        loh3.run(Path(sys.argv[2]), sys.argv[3])
    elif len(sys.argv) > 4 and sys.argv[1] == "reduce" and set(sys.argv[4:]) <= set(VARIANTS):
        loh3.reduce(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4:])
    else:
        sys.exit(__doc__)
