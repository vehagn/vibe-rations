#!/usr/bin/env bash
# Makes model files of GO_3D_OBS's central inline (2001, y = 50 km) from what fetch.sh
# fetched, with `vibe-rations extrude`: sections, (nz, nx), beside the configurations that use
# them (git-ignored):
#
#   50m/          the inline averaged onto 50 m nodes, with Qp and Qs     line-true.toml,
#                                                                         elastic-true.toml
#   50m-smooth/   the same with its rock smoothed over 2 km              line.toml, elastic.toml
#                                                                         (starts)
#   25m/          the inline as it is, on its own 25 m samples
#
# GO_3D_OBS's speeds are in m/s and its densities in kg/m³ (water 1500 and 1000), and its
# seabed hard: at 50 m, 25 nodes holding water take the rock's averages alone (`extrude`).
set -euo pipefail
cd "$(dirname "$0")/../.."
raw=data/go_3d_obs/GO_3D_OBS_SAMP
here=examples/go_3d_obs
extrude=(cargo run --release --quiet --bin vibe-rations -- extrude
  "$raw"/{vp,vs,rho}_ws_2001.su --qp "$raw/qp_ws_2001.su" --qs "$raw/qs_ws_2001.su"
  --input-spacing 25)
"${extrude[@]}" --spacing 50 --out "$here/50m"
"${extrude[@]}" --spacing 50 --smooth 2000 --out "$here/50m-smooth"
"${extrude[@]}" --spacing 25 --out "$here/25m"
