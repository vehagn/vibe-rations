#!/usr/bin/env bash
# Fetches the SEG/EAGE Overthrust model (Aminzadeh et al. 1996) as SLIM's HDF5 copy on
# Zenodo (Aminzadeh and Brac 1997, doi 10.5281/zenodo.4252588, CC BY 4.0, "Copyright 1997
# Society of Exploration Geophysicists"), 531 MB, into data/overthrust unless it is there, checks it against the
# MD5 sum Zenodo publishes and prints its SHA-256 for the run's journal. Then
# make_model.py writes the model files of the L2 baselines beside this script.
set -euo pipefail
cd "$(dirname "$0")/../.."
dir=data/overthrust
file="$dir/overthrust_3D_true_model.h5"
mkdir -p "$dir"
if [[ ! -f $file ]]; then
  echo "downloading $file (531 MB)" >&2
  curl -fSL -o "$file.part" \
    "https://zenodo.org/records/4252588/files/overthrust_3D_true_model.h5?download=1"
  mv "$file.part" "$file"
fi
echo "ae4082cdcebbc7714eedd382d7925804  $file" | md5sum --check --quiet
sha256sum "$file"
