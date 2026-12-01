"""What the report's scripts share: reading the solver's .npy files, writing the small CSV
and JSON files the report's LaTeX reads, and drawing a 2D field as a PNG.

Standard library only, so the report needs nothing beyond the dev container's Python. A
script under report/experiments/ finds this package with

    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
    import reportlib
"""

from __future__ import annotations

import array
import ast
import json
import os
import struct
import sys
import zlib
from pathlib import Path
from typing import Iterable, Sequence

ROOT = Path(__file__).resolve().parents[2]


def data_dir(experiment: str) -> Path:
    """Where an experiment's committed data go: where `report.py run` says, and otherwise
    under out/report/, so that a script run by hand never touches the committed data."""
    given = os.environ.get("VIBE_RATIONS_REPORT_DATA")
    path = Path(given) if given else ROOT / "out" / "report" / "data" / experiment
    path.mkdir(parents=True, exist_ok=True)
    return path


def raw_dir(experiment: str) -> Path:
    """Where an experiment's bulky, uncommitted outputs go."""
    given = os.environ.get("VIBE_RATIONS_REPORT_RAW")
    path = Path(given) if given else ROOT / "out" / "report" / "raw" / experiment
    path.mkdir(parents=True, exist_ok=True)
    return path


def load_npy(path: Path | str) -> tuple[tuple[int, ...], array.array]:
    """An .npy file as the solver writes them (little-endian f4 or f8, C order): its shape
    and its values, row-major."""
    blob = Path(path).read_bytes()
    if blob[:6] != b"\x93NUMPY":
        raise ValueError(f"{path}: not an .npy file")
    major = blob[6]
    if major == 1:
        (length,) = struct.unpack("<H", blob[8:10])
        start = 10
    else:
        (length,) = struct.unpack("<I", blob[8:12])
        start = 12
    header = ast.literal_eval(blob[start : start + length].decode("latin-1"))
    if header["fortran_order"]:
        raise ValueError(f"{path}: Fortran order isn't supported")
    code = {"<f4": "f", "<f8": "d", "<i4": "i", "<i8": "q"}.get(header["descr"])
    if code is None:
        raise ValueError(f"{path}: unsupported dtype {header['descr']}")
    values = array.array(code)
    values.frombytes(blob[start + length :])
    if sys.byteorder != "little":
        values.byteswap()
    return tuple(header["shape"]), values


def thin(count: int, limit: int) -> range:
    """Indices of at most about `limit` of `count` samples, evenly spaced from the first:
    what a plotted curve needs, and what keeps the committed files small."""
    return range(0, count, max(1, -(-count // limit)))


def number(value: float, digits: int = 6) -> str:
    """A number with `digits` significant digits, as short as it gets."""
    return f"{value:.{digits}g}"


def write_csv(
    path: Path | str,
    header: Sequence[str],
    rows: Iterable[Sequence[object]],
    digits: int = 6,
) -> None:
    """A comma-separated table: a header and rows, floats to `digits` significant digits."""
    with Path(path).open("w") as f:
        f.write(",".join(header) + "\n")
        for row in rows:
            cells = [number(c, digits) if isinstance(c, float) else str(c) for c in row]
            f.write(",".join(cells) + "\n")


def write_values(directory: Path | str, values: dict, digits: int = 6) -> None:
    """values.json: the numbers and words the text quotes as \\val{<experiment>/<key>}.
    Floats are kept to `digits` significant digits, like the CSV files', so \\val prints
    10 and not 10.000000000000009; whole numbers and words stand as they are."""
    rounded = {
        key: float(number(value, digits)) if isinstance(value, float) else value
        for key, value in values.items()
    }
    path = Path(directory) / "values.json"
    path.write_text(json.dumps(rounded, indent=2, ensure_ascii=False) + "\n")


# The report's colour maps, as report/preamble.tex defines them for pgfplots, so a PNG drawn
# here matches a colour bar drawn there: `viridis` for models (pgfplots' own viridis, whose
# stops these are), `diverging` for signed fields, differences and gradients, drawn
# symmetric about zero (`vrdiverging`: ColorBrewer's RdBu, blue negative), and `sequential`
# for magnitudes (`vrsequential`).
COLORMAPS = {
    "viridis": [
        (68, 1, 84), (72, 23, 105), (71, 42, 122), (67, 61, 132), (61, 78, 138),
        (53, 94, 141), (46, 109, 142), (41, 123, 142), (35, 137, 141), (31, 151, 139),
        (33, 165, 133), (46, 179, 124), (70, 192, 111), (101, 203, 94), (137, 213, 72),
        (176, 221, 47), (216, 226, 25), (253, 231, 37),
    ],
    "diverging": [
        (0x05, 0x30, 0x61), (0x21, 0x66, 0xAC), (0x43, 0x93, 0xC3), (0x92, 0xC5, 0xDE),
        (0xD1, 0xE5, 0xF0), (0xF7, 0xF7, 0xF7), (0xFD, 0xDB, 0xC7), (0xF4, 0xA5, 0x82),
        (0xD6, 0x60, 0x4D), (0xB2, 0x18, 0x2B), (0x67, 0x00, 0x1F),
    ],
    "sequential": [(0xF4, 0xF8, 0xFE), (0x9D, 0xC8, 0xF7), (0x25, 0x7D, 0xE0), (0x0E, 0x3D, 0x7E)],
}


def _colour(stops: list[tuple[int, int, int]], x: float) -> tuple[int, int, int]:
    x = min(max(x, 0.0), 1.0) * (len(stops) - 1)
    i = min(int(x), len(stops) - 2)
    t = x - i
    return tuple(round(a + (b - a) * t) for a, b in zip(stops[i], stops[i + 1]))


def write_png(
    path: Path | str,
    rows: Sequence[Sequence[float]],
    lo: float,
    hi: float,
    colormap: str = "sequential",
    scale: int = 1,
) -> None:
    """A 2D field as an RGB PNG, the first row on top, coloured from `lo` to `hi` with one
    of the report's colour maps; `scale` repeats each value over a square of pixels."""
    stops = COLORMAPS[colormap]
    span = (hi - lo) or 1.0
    height, width = len(rows), len(rows[0])
    lines = bytearray()
    for row in rows:
        line = bytearray([0])
        for value in row:
            line += bytes(_colour(stops, (value - lo) / span)) * scale
        lines += line * scale

    def chunk(kind: bytes, body: bytes) -> bytes:
        return (
            struct.pack(">I", len(body))
            + kind
            + body
            + struct.pack(">I", zlib.crc32(kind + body))
        )

    header = struct.pack(">IIBBBBB", width * scale, height * scale, 8, 2, 0, 0, 0)
    Path(path).write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(lines), 9))
        + chunk(b"IEND", b"")
    )
