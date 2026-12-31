#!/usr/bin/env bash
# Vortex shedding behind a circular cylinder in a channel at Re = 100, from a DXF drawing, with the
# Rust engine: the case 2D-2 of the DFG benchmark (Schäfer and Turek, 1996).
#
#   scripts/run_rust.sh [CELL] [FAR] [DURATION] [COURANT] [FROM]
#
# Cell sizes in millimetres at the walls and far from them, the time to follow in seconds, the
# largest Courant number and the time the averages start at. Default 5 15 7 2 4.
set -euo pipefail

cell="${1:-5}"
far="${2:-15}"
duration="${3:-7}"
courant="${4:-2}"
from="${5:-4}"
vortia="${VORTIA:-vortia}"
work="$(mktemp -d)"
trap 'rm -r "$work"' EXIT

pairs() { printf '%s\n' "$@"; }
line() { pairs 0 LINE 8 "$1" 10 "$2" 20 "$3" 11 "$4" 21 "$5"; }
{
    pairs 0 SECTION 2 HEADER 9 '$INSUNITS' 70 4 0 ENDSEC 0 SECTION 2 ENTITIES
    line floor 0 0 2200 0
    line outlet 2200 0 2200 410
    line ceiling 2200 410 0 410
    line inlet 0 410 0 0
    pairs 0 CIRCLE 8 cylinder 10 200 20 200 40 50
    pairs 0 ENDSEC 0 EOF
} > "$work/channel.dxf"

"$vortia" new region "$work/case" "$work/channel.dxf" viscosity=0.001 speed=1 parabolic-inlet=1 \
    cell-size="$cell" far-cell-size="$far" duration="$duration" courant="$courant" \
    reference-length=100
"$vortia" solve "$work/case" > "$work/log"
"$vortia" history "$work/case" forces -from "$from"
