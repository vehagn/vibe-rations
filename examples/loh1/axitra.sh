#!/usr/bin/env bash
# Fetches Axitra (Coutant's discrete-wavenumber code for point sources in a stack of flat
# layers; Cotton & Coutant 1997) at a fixed commit into data/loh1/axitra unless it is there,
# checks the commit, and builds its moment version, so that LOH.1 has a second reference
# computed by another method than the one the test's organisers used
# (report/experiments/benchmarks/loh1-axitra.py). Axitra is GPL, so it is fetched and built
# here rather than kept in this repository. It is built without the release's -Ofast, which
# lets the compiler reorder floating-point sums.
#
# Needs git, make and gfortran with OpenMP (on Debian or Ubuntu: apt-get install gfortran).
# The clone is about 1 MB and the build takes seconds.
set -euo pipefail
cd "$(dirname "$0")/../.."
dir=data/loh1/axitra
commit=dffdef9d78ecf7a6fcfd5322f5b73259c831113f
src=$dir/MOMENT_DISP_F90_OPENMP/src
if [[ ! -d $dir/.git ]]; then
  echo "cloning Axitra into $dir" >&2
  mkdir -p data/loh1
  git clone --quiet https://github.com/coutanto/axitra "$dir"
  git -C "$dir" -c advice.detachedHead=false checkout --quiet "$commit"
fi
if [[ $(git -C "$dir" rev-parse HEAD) != "$commit" ]]; then
  echo "$dir is not Axitra at $commit" >&2
  exit 1
fi
if [[ ! -x $src/axitra ]]; then
  make -C "$src" axitra FC=gfortran FFLAGS="-O2 -cpp -fopenmp -fPIC" >"$dir/build.log" 2>&1 ||
    { tail -20 "$dir/build.log" >&2; exit 1; }
fi
echo "$src/axitra"
