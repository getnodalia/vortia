# Vortia CFD study

Drawing `tunnel.dxf` (sha256 `7764e22754b2273e7ccca212ed8de4a1f631c3ae5ab10419fe4cc971689bb4aa`), speed 20.0000 m/s, kinematic viscosity 0.000015 m²/s.

## What was solved

| Case | Physics (what actually ran) | Solver | Cells | Stopped because |
|---|---|---|---|---|
| potential | Incompressible potential flow (irrotational, inviscid; no boundary layer, no separation, no drag) | potentialFoam | 923 | direct solution: one linear solve of the potential, to a residual below 1e-12 |
| rans | Incompressible RANS, k-omega SST with wall functions (steady, viscous, turbulent) | simpleFoam | 923 | residual controls met at iteration 158 |
| rans-fine | Incompressible RANS, k-omega SST with wall functions (steady, viscous, turbulent) | simpleFoam | 2776 | residual controls met at iteration 237 |

The potential-flow case has **no viscosity and no turbulence**: no boundary layer, no separation and no drag, and its pressure is Bernoulli's. It shares the RANS case's geometry, boundaries and mesh, so the comparison shows what viscosity changes and nothing else.

## Checks

| Case | Mass balance | Monitored speed, last change | Mesh checks |
|---|---|---|---|
| potential | -4.87e-12 % | n/a (direct solution) | pass |
| rans | +1.22e-6 % | 2.94e-7 | pass |
| rans-fine | -2.35e-6 % | 5.32e-8 | pass |

## Mesh refinement (RANS, 923 → 2776 cells)

| Quantity | Base mesh | Fine mesh | Change |
|---|---|---|---|
| mean velocity, section 1 (x = 0.180 m) (m/s) | 20.0325 | 20.0831 | +0.25 % |
| mean velocity, section 2 (x = 0.540 m) (m/s) | 19.9386 | 19.9940 | +0.28 % |
| mean velocity, section 3 (x = 0.900 m) (m/s) | 32.4903 | 32.2339 | -0.79 % |
| mean velocity, section 4 (x = 1.260 m) (m/s) | 39.6416 | 40.2320 | +1.49 % |
| mean velocity, section 5 (x = 1.620 m) (m/s) | 40.3385 | 40.3648 | +0.07 % |
| pressure drop, first to last section (m2/s2) | 649.0812 | 633.3371 | -2.43 % |
| peak speed over the profiles (m/s) | 45.2244 | 42.7388 | -5.50 % |

Two meshes give the change between them. They do not give a grid convergence index, which needs three.

## Warnings

- potential: the flow through a section differs 10.9 % from the inflow (the section integrals use cell values; a finer mesh reduces it)

## Limits

- 2D, one cell deep; section integrals use cell-centred values, so they differ a little from the face fluxes the mass balance uses; the viscous run uses wall functions, so the first cell off a wall should sit at y+ above about 30 (its range is in each case's verification block).
- Incompressible: the speed is kept below 100 m/s (Mach 0.3).
- The potential solution has sharp-corner speed peaks that real flow does not have.
- The digest in `study.json` detects a change to a file; it is not a signature or an approval.
