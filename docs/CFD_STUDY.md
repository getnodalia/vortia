# CFD study: from a DXF to a reproducible project

`vortia study` (crate `vortia-study`) turns a DXF into a folder you can close, reopen and check:

```text
my-study/
  geometry/<drawing>.dxf     the drawing, copied
  study-settings.json        speed, viscosity, cell size, sections, refinement
  cases/potential|rans|rans-fine/   ordinary Vortia cases (0/, constant/, system/)
  results/                   CSV, .vtu, .svg, summary.md
  study.json                 sealed record: inputs, hashes, checks, warnings, history
  archive/NNN/               earlier runs whose inputs have since changed
```

| Command | What it does |
|---|---|
| `vortia study inspect FILE.dxf [scale=F]` | Extent in mm, each layer as inlet / outlet / symmetry / wall with its length, and plain-language problems (no inlet or outlet and the layers found instead, a wrong unit, an open outline). |
| `vortia study new DIR FILE.dxf [NAME=VALUE]` | Refuses a drawing with problems; otherwise writes the settings (cell size defaults to the longest side / 100). |
| `vortia study run DIR` | Meshes with the own triangle mesher, solves the three cases, measures, exports and seals. |
| `vortia study status DIR` | Compares the drawing, settings and case files with the hashes in `study.json`. Exit 3 when not current. |

## Models, and what each one is

- **potential**: incompressible potential flow, ∇²Φ = 0, U = ∇Φ (`potentialFoam`). Inviscid and
  irrotational: no boundary layer, no separation, no drag. Pressure is Bernoulli's. It is not a
  viscous solution and every output says so.
- **rans**: incompressible steady RANS, k-ω SST with wall functions (`simpleFoam`).
- **rans-fine**: the same on a mesh refined by `refinement` (default 2).

All three share the geometry, the boundary conditions, the mesh (potential and rans) and the
sampling sections, so the comparison shows what viscosity changes and nothing else.

## Verification recorded per case

Mass balance, residual history (`results/residuals-*.csv`), the monitored speed's last change and
last-five spread, the stop cause (e.g. "residual controls met at iteration 158" or the iteration
limit), mesh quality (non-orthogonality, skewness), and mean y+ on the walls for RANS. Failed
checks become warnings in `study.json` and `summary.md`. Two meshes give the change between them,
not a grid convergence index, which needs three.

## Traceability

Each case records the sha256 of its mesh, its configuration and its result, plus the drawing and
settings hashes. Editing the drawing or settings makes `status` report `stale`; `run` then moves
the earlier run to `archive/NNN/` and keeps it in the `history` of the new record. Editing a case
file by hand is reported as `modified`. The digest detects a change; it is not a signature.

## Exports

`results/`: `profiles.csv` (pressure and velocity at the common sections), `sections.csv`,
`axis.csv`, `comparison.csv`, `residuals-*.csv`, `monitor-*.csv`, `*.vtu` for ParaView, and
black-and-white SVG figures (dash patterns and markers, no colour needed to read them).

## Results on the example (`examples/wind-tunnel-study`)

Mesh 923 → 2776 cells. Mass balance below 1e-5 % in all three. Both RANS runs stop on residual
controls (158 and 237 iterations). Fine against base: section mean velocities −0.8 % to +1.5 %,
pressure drop −2.4 %, peak speed −5.5 %. Those are the numbers in the example folder; since
2026-12-30 the cases correct the gradient on triangles and the same study gives −1.2 % and −4.4 %.

## Limits

- Run only on Linux (cloud). **Nothing was run on macOS**: opening in the app, saving, closing,
  reopening and recovering the study there is untested. No external backend is needed; the
  mesher and solvers are Vortia's own.
- 2D, one cell deep, incompressible (speed ≤ 100 m/s).
- The potential case's flow through a section differs about 11 % from the inflow because the
  section integrals use cell-centred values and the potential has speed peaks at the contraction
  corners; the exact mass balance uses face fluxes and is zero. It is reported as a warning.
- Mean y+ on the example's walls is outside 30–300 (reported as a warning): the wall-function
  results are indicative there.
- The app does not yet show the import report or mesh quality of a study; they are in the CLI,
  `study.json` and `summary.md`.
