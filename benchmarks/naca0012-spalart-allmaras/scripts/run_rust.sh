#!/bin/sh
# Runs the NACA 0012 sweep on Vortia's own engine and prints one line per angle.
# usage: run_rust.sh WORKDIR [default|sst|fine|medium]
set -eu
work=${1:?usage: run_rust.sh WORKDIR [default|sst|fine|medium]}
mesh=${2:-default}
here=$(cd "$(dirname "$0")" && pwd)
vortia=${VORTIA:-$here/../../../rust/target/release/vortia}
case $mesh in
  medium) cells="cells-chord=60 cells-normal=32 cells-wake=20 yplus=30"; angles="0 2 5 8 10 12" ;;
  fine) cells="cells-normal=64 yplus=30"; angles="0 10 15" ;;
  default) cells=""; angles="0 5 10 15" ;;
  sst) cells="model=1"; angles="0 10 15" ;;
  *) echo "mesh is default, sst, fine or medium" >&2; exit 2 ;;
esac
mkdir -p "$work"
for alpha in $angles; do
  dir="$work/alpha$alpha"
  "$vortia" new airfoil "$dir" alpha="$alpha" $cells >/dev/null
  (cd "$dir" && "$vortia" blockmesh >/dev/null && "$vortia" solve >log 2>&1 && "$vortia" airfoil . | head -3)
done
