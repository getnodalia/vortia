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
| Inviscid case on Fluent's own mesh (30 kPa): inside the nozzle | Agrees with Fluent cell by cell with first-order reconstruction: pressure 0.4 %, temperature 0.3 %, Mach 0.004 (volume-weighted mean difference over the 4588 nozzle cells) | run of 2026-12-17 below |
| Same case: jet and exterior region | **Not reproduced** | run of 2026-12-17 below |
| Viscous cases (Spalart-Allmaras) on that mesh | Not reproduced | not run to the end |
| A runnable compressible case straight from the Fluent case, with its conditions | Missing: the importer only writes incompressible cases; conditions were written by hand | — |
| Convergence declared by the solver | Missing for this solver: runs end at the iteration limit | `vortia-convergence.json`, status `limit` |
| Exit and axis profiles, contours, report like the practice's | Partly: `vortia sample` and `vortia export` give the data; no ready-made deliverable | — |
| The same from the application window | Not done for the axisymmetric compressible case | — |

So the whole practice **cannot yet be repeated in Vortia**. The part that runs end to end is the
inviscid flow inside the nozzle.

## The run on Fluent's mesh (2026-12-17, Vortia 0.33.0, Linux)

Fluent's mesh written as a 5° wedge, conditions set by hand (total pressure inlet, far field at
30 kPa total pressure, outlet at 30 kPa where the flow leaves subsonic), `vortiaCentralFoam` with
local time stepping, started from the quasi-1D nozzle solution with the exterior at rest. Compared
with Fluent's solved inviscid 30 kPa case, same cells, volume-weighted mean difference:

| Run | Nozzle (4588 cells) | Jet, r < 0.2 m (18 002 cells) | Exterior (46 968 cells) |
|---|---|---|---|
| `Minmod` reconstruction, 7700 iterations | p 0.7 %, T 1.0 %, Mach 0.032 | p 53 %, T 23 % | p 12 %, T 20 % |
| same, continued | stops at iteration 7814: a cell on the far-field boundary reaches zero pressure | | |
| `upwind` reconstruction, 12 000 iterations (finishes) | p 0.4 %, T 0.3 %, Mach 0.004 | p 46 %, T 15 %, Mach 0.57 | p 5 %, T 17 %, Mach 0.21 |

What is wrong outside the nozzle: with `upwind` the exterior carries a stream of Mach 0.2 to 0.35
towards the outlet where Fluent has 0.01 to 0.05, 4 to 9 kg/s cross the far field and the outlet
against 0.22 kg/s of jet, and the values keep moving between samples, so it is not a steady
solution. Making the far field an open boundary at static pressure does not change that with
`upwind`, and with `Minmod` the run stops sooner (iteration 695). The explicit scheme with local
time steps does not damp the exterior; Fluent's solver is implicit.

## Next cycles, by impact

1. The exterior region: a steady density-based step that damps the exterior (implicit, or a
   far-field condition built on the characteristics that neither reflects nor empties a cell),
   until the jet and the exterior agree with Fluent's inviscid 30 kPa data as the nozzle does.
2. Import a Fluent density-based case as a runnable case with its own conditions, so the
   comparison needs no hand-written files.
3. Viscous walls with Spalart-Allmaras for the axisymmetric case, compared with the three viscous
   Fluent cases.
4. Convergence that can be declared: remove the limit cycle of the explicit scheme or add an
   implicit density-based step.
5. The mass-flow difference at a sharp throat, checked against an independent solution.
6. Deliverables: exit and axis profiles and the report, and the case in the application window.
