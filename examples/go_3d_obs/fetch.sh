#!/usr/bin/env bash
# Fetches GO_3D_OBS's 2D samples (Górszczyk & Operto 2021): vp, vs, rho, Qp and Qs of five
# inlines 25 km apart through the 3D model of a subduction zone, 175 km along dip by 30 km
# deep at 25 m, as Seismic Unix files in one tar of 842 MB, and the user manual, into
# data/go_3d_obs unless they are there; checks them against go_3d_obs.sha256 (the authors'
# own sums, from the SHA256SUM beside the files) and unpacks the tar there. The whole 3D
# model is 132 GB a parameter, and isn't fetched. `just go-3d-obs` runs this, then
# convert.sh.
#
# The model is licensed CC BY-NC-SA 4.0 (doi:10.25171/InstGeoph_PAS_IGData-NCN36-2020-001):
# its files and what is made of them stay out of the repository.
set -euo pipefail
cd "$(dirname "$0")/../.."
dir=data/go_3d_obs
mkdir -p "$dir"
for file in GO_3D_OBS_MANUAL.pdf GO_3D_OBS_SAMP.tar; do
  [[ -f $dir/$file ]] && continue
  echo "downloading $dir/$file" >&2
  curl -fsSL -o "$dir/$file.part" "https://geodata.igf.edu.pl/go_3d_obs/$file"
  mv "$dir/$file.part" "$dir/$file"
done
(cd "$dir" && sha256sum --check --quiet) < examples/go_3d_obs/go_3d_obs.sha256
if [[ ! -f $dir/GO_3D_OBS_SAMP/qs_ws_4001.su ]]; then
  tar --no-same-owner --no-same-permissions -xf "$dir/GO_3D_OBS_SAMP.tar" -C "$dir" \
    --wildcards 'GO_3D_OBS_SAMP/*_ws_*.su'
fi
