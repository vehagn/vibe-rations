#!/usr/bin/env bash
# Fetches the reference solution of the LOH.3 test (examples/loh3.toml) into data/loh3 unless
# it is there, and checks its SHA-256 sum: the frequency–wavenumber solution at the station
# 10 km from the epicentre for quality factors that do not change with frequency (Day et al.
# 2001), as the SW4 project keeps it (tools/LOH.3_prose_corrected at its tag v3.0; SW4 is
# GPL, so the file is fetched rather than kept here). Its rows and units are those of LOH.1's
# file (examples/loh1/fetch.sh), and examples/loh3/compare.py reads it.
set -euo pipefail
cd "$(dirname "$0")/../.."
dir=data/loh3
file="$dir/LOH.3_prose_corrected"
mkdir -p "$dir"
if [[ ! -f $file ]]; then
  echo "downloading $file (117 kB)" >&2
  curl -fsSL -o "$file.part" https://raw.githubusercontent.com/geodynamics/sw4/v3.0/tools/LOH.3_prose_corrected
  mv "$file.part" "$file"
fi
echo "9a83617304001a519c206c0e9f9d5184e0a70d5dfdcef5c838c5d47c0b3465ce  $file" | sha256sum --check --quiet
