#!/usr/bin/env bash
# Fetches the reference solution of the LOH.1 test (examples/loh1.toml) into data/loh1 unless
# it is there, and checks its SHA-256 sum: the frequency–wavenumber solution at the station
# 10 km from the epicentre that the test's organisers distributed (Day et al. 2001), as the
# SW4 project keeps it (tools/LOH.1_prose3 at its tag v3.0; SW4 is GPL, so the file is fetched
# rather than kept here). 2048 rows 8 ms apart: the time, and the vertical, radial and
# transverse velocity for a moment rate that is a spike, to be scaled by -1e5, 1e5 and 1e5
# and convolved with the source's moment rate (as SW4's tools/ReadUHS.m does;
# report/experiments/benchmarks/loh1.py is this repository's reader).
set -euo pipefail
cd "$(dirname "$0")/../.."
dir=data/loh1
file="$dir/LOH.1_prose3"
mkdir -p "$dir"
if [[ ! -f $file ]]; then
  echo "downloading $file (117 kB)" >&2
  curl -fsSL -o "$file.part" https://raw.githubusercontent.com/geodynamics/sw4/v3.0/tools/LOH.1_prose3
  mv "$file.part" "$file"
fi
echo "dc3c6da8d084cb5e17a19cc081384f29211971c6119c5a8569033c55cc78df34  $file" | sha256sum --check --quiet
