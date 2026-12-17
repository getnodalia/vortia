# The Ansys nozzle practice in Vortia: what is reproduced

State on 2026-12-17, Vortia 0.33.0. The practice is a Workbench project with six solved Fluent
cases of one rocket nozzle discharging into an exterior region, and a separate drawing (DXF) of a
second nozzle. This page says what Vortia does with each part today. Nothing here is called
validated.

## The practice

- One mesh for the six cases: 69 558 triangles, the nozzle plus an exterior region, patches
  inlet, wall, farfield and outlet. Axisymmetric, density-based.
- Inlet total pressure 2 501 558 Pa at 2800 K; exterior at 20, 30 and 40 kPa and 300 K; gas of
  molar mass 24 with cp 1501.22 J/(kg K) (γ 1.30).
- Three inviscid cases and three viscous ones (Spalart-Allmaras), one per exterior pressure.
- Deliverables: contours, profiles across the exit and along the axis, mass flow.

## What Vortia does today

| Step | State | Evidence |
|---|---|---|
| Open the Workbench project and list its cases and conditions | Works | `vortia workbench PROJECT.wbpj` |
| Read Fluent's mesh and write it as a wedge | Works | `vortia fluenttofoam -wedge 5 X.cas.h5 DIR`: 69 558 cells |
| Read Fluent's solved cell data for comparison | Works | `vortia workbench --export-table CAS DAT OUT.csv` |
| Nozzle alone, inviscid, from a drawing with an axis | Works, mass flow 5 to 10 % under the quasi-1D value, cause not verified | [`SUPERSONIC_NOZZLE.md`](SUPERSONIC_NOZZLE.md) |
| Inviscid case on Fluent's own mesh, with the exterior region (30 kPa) | **Does not finish**: stops at iteration 7814 of 30 000 with "no positive conservative update" | run of 2026-12-17, conditions set by hand |
| Viscous cases (Spalart-Allmaras) on that mesh | Not reproduced | not run to the end |
| A runnable compressible case straight from the Fluent case, with its conditions | Missing: the importer only writes incompressible cases; conditions were written by hand | — |
| Convergence declared by the solver | Missing for this solver: runs end at the iteration limit | `vortia-convergence.json`, status `limit` |
| Exit and axis profiles, contours, report like the practice's | Partly: `vortia sample` and `vortia export` give the data; no ready-made deliverable | — |
| The same from the application window | Not done for the axisymmetric compressible case | — |

So the whole practice **cannot yet be repeated in Vortia**. The part that runs end to end is the
inviscid flow inside the nozzle.

## Next cycles, by impact

1. The exterior region: find why the run on Fluent's mesh stops (the jet boundary and the
   farfield start), make it finish, and compare cell by cell with Fluent's inviscid 30 kPa data.
2. Import a Fluent density-based case as a runnable case with its own conditions, so the
   comparison needs no hand-written files.
3. Viscous walls with Spalart-Allmaras for the axisymmetric case, compared with the three viscous
   Fluent cases.
4. Convergence that can be declared: remove the limit cycle of the explicit scheme or add an
   implicit density-based step.
5. The mass-flow difference at a sharp throat, checked against an independent solution.
6. Deliverables: exit and axis profiles and the report, and the case in the application window.
