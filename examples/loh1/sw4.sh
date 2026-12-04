#!/usr/bin/env bash
# Fetches SW4 at its tag v3.0 (Petersson & Sjögreen's fourth-order finite-difference code,
# from the Computational Infrastructure for Geodynamics) into data/loh1/sw4 unless it is
# there, checks the commit, and builds it, so that LOH.1 can be run by a second code
# (report/experiments/benchmarks/loh1-sw4.py). SW4 is GPL, so it is fetched and built here
# rather than kept in this repository.
#
# Needs git, make, an MPI C++ compiler and BLAS and LAPACK; on Debian or Ubuntu
#   apt-get install libopenmpi-dev openmpi-bin liblapack-dev libblas-dev
# The build takes about a minute on four cores.
set -euo pipefail
cd "$(dirname "$0")/../.."
dir=data/loh1/sw4
commit=13e6d431976f7fc49124c997bf87353aa7afd35e
if [[ ! -d $dir/.git ]]; then
  echo "cloning SW4 v3.0 into $dir" >&2
  mkdir -p data/loh1
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch v3.0 https://github.com/geodynamics/sw4 "$dir"
fi
if [[ $(git -C "$dir" rev-parse HEAD) != "$commit" ]]; then
  echo "$dir is not SW4's v3.0 ($commit)" >&2
  exit 1
fi
if [[ ! -x $dir/optimize_mp/sw4 ]]; then
  # No PROJ (the test needs no map projection), OpenMP on, double precision as released.
  make -C "$dir" sw4 proj=no openmp=yes CXX=mpicxx FC=gfortran \
    EXTRA_LINK_FLAGS="-llapack -lblas -lgfortran" -j "$(nproc)" >"$dir/build.log" 2>&1 ||
    { tail -20 "$dir/build.log" >&2; exit 1; }
fi
echo "$dir/optimize_mp/sw4"
