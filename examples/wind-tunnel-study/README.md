# Wind-tunnel study

A half wind tunnel with a 2:1 contraction (air, 20 m/s, 1800 × 300 mm), taken from a DXF to a
sealed, reproducible study: one potential-flow case and one viscous RANS case on the same mesh,
plus the RANS case again on a finer mesh.

```sh
vortia study new my-study examples/wind-tunnel-study/geometry/tunnel.dxf
vortia study run my-study      # solves the three cases, writes results/ and study.json
vortia study status my-study   # current | stale | modified (exit code 3 when not current)
```

Committed here: the drawing, the settings, `study.json` (inputs, mesh and result hashes, the
checks, the stop causes) and `results/` (CSV, ParaView `.vtu`, black-and-white SVG, `summary.md`).
The solved cases (about 16 MB) are not committed: `vortia study run` regenerates them. Layers in
the DXF are `inlet`, `outlet`, `symmetry`; everything else is a wall; units are mm.

Results from the Linux cloud build. Nothing here was run on macOS.
