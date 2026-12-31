# Vortex shedding behind a cylinder at Re = 100 (2D, from a DXF drawing)

| Field | Value |
|---|---|
| Level | Comparison with published computations (code verification, not an experiment) |
| Physics | Transient incompressible laminar flow, Re = Ū D / ν = 100 |
| Geometry | The DFG channel, case 2D-2 of Schäfer and Turek (1996): 2.2 × 0.41 m, a cylinder of D = 0.1 m with its centre at (0.2, 0.2) m, 1 cm off the axis; drawn in millimetres in a DXF file that `scripts/run_rust.sh` writes |
| Conditions | Parabolic inlet of mean speed 1 m/s, ν = 0.001 m²/s, zero pressure at the outlet, no slip on the walls |
| References | [FEATFLOW, TU Dortmund](https://wwwold.mathematik.tu-dortmund.de/~featflow/en/benchmarks/cfdbenchmarking/flow/dfg_benchmark2_re100.html): C_D 3.1569 to 3.2200 (mean 3.1884), C_L −1.0206 to 0.9859, St 0.30188. [Bounds of the 1996 benchmark](https://www2.karlin.mff.cuni.cz/~hron/NMMO403/dfg_benchmark_results.pdf): largest C_D 3.22 to 3.24, largest C_L 0.99 to 1.01, St 0.295 to 0.305 |
| Scheme | `pimpleFoam`: `backward` in time, one outer pass started from the last two steps (`extrapolate yes`), `ddtCoupling full`, `linearUpwind`, `skewCorrected linear` for grad(U) and the flux |
| Vortia API | `vortia new region DIR channel.dxf duration=… parabolic-inlet=1 …`, `vortia solve`, `vortia history DIR forces -from T` |

## Acceptance

The roadmap asked for the Strouhal number within 2 % before the solver existed
(`docs/architecture/professional-roadmap.md`, item 2). The automatic test
`a_cylinder_sheds_vortices_at_the_published_pace` runs 8 / 16 mm cells with a largest Courant number of 4 on every change, with
wider bands, 5 % for the Strouhal number and 3 % for the mean drag, chosen after seeing its result.

## Recorded result (2026-12-31, Linux)

Five meshes whose far cells are always twice those at the walls, largest Courant number 2, 7 s. The
means are over the last whole period of the lift, by when they repeat to the fourth digit.

| Cells at the walls (mm) | Cells | St | Mean C_D | C_L |
|---|---|---|---|---|
| 4.36 | 21 559 | 0.2976 (−1.4 %) | 3.210 (+0.7 %) | −1.045 to 1.037 |
| 4 | 25 293 | 0.2977 (−1.4 %) | 3.198 (+0.3 %) | −1.014 to 1.041 |
| 3.364 | 34 360 | 0.2996 (−0.8 %) | 3.192 (+0.1 %) | −1.055 to 0.993 |
| 2.828 | 46 756 | 0.3006 (−0.4 %) | 3.179 (−0.3 %) | −1.014 to 0.964 |
| 2.378 | 64 527 | 0.3014 (−0.2 %) | 3.173 (−0.5 %) | −0.984 to 0.954 |
| FEATFLOW | | 0.3019 | 3.188 | −1.021 to 0.986 |

The target is met on all five. What the series says about the error of the finest mesh, by the
least-squares procedure of
[Eça and Hoekstra (2014)](https://www.marin.nl/en/publications/a-procedure-for-the-estimation-of-the-numerical-uncertainty-of-cfd-calculations-based-on-grid-refinement-studies)
(`vortia convergence`):

| | Order | For no cell size | Uncertainty | Scatter about the fit | Difference with the reference |
|---|---|---|---|---|---|
| St | 1.2 | 0.3052 | ±1.7 % | 0.1 % | −0.2 % |
| Mean C_D | 1.4 | 3.146 | ±1.2 % | 0.1 % | −0.5 % |

Both references lie inside the uncertainty. **The drag is not heading for its reference, though**: it
crosses it and the series points 1.3 % below. The swing of the lift goes the same way, from 1.04 to 0.97
against 1.00. The time step is not the reason on coarse meshes (with half of it the 8 and 5.657 mm ones
change by 0.04 % in C_D and 0.07 % in St); it has not been looked into further. With 10 / 20 mm the mesh
is too coarse for this flow and the lift does not swing about zero.

**Correction.** Until 2026-12-31 this page listed meshes of 8, 6.727, 5.657, 4.757, 4 and 2.828 mm as one
series and said that the drag did not converge regularly (±9.4 %). They were not a series: a drawn curve
is cut every 5 degrees at least, 72 edges of 4.36 mm on this cylinder, so the first four had the same
cells on it and only changed away from it. `vortia new region` now says so when it happens.

## The same channel, steady, at Re = 20 (case 2D-1)

Same drawing with `speed=0.2` and no `duration` (`simpleFoam`), against
[FEATFLOW's C_D of 5.5795](https://wwwold.mathematik.tu-dortmund.de/~featflow/en/benchmarks/cfdbenchmarking/flow/dfg_benchmark1_re20.html).
C_D is the force `vortia forces DIR cylinder` prints over ½ Ū² D t, with t = 10 mm.

| Cells at the walls (mm), twice that far away | Edges on the cylinder | C_D | Difference |
|---|---|---|---|
| 4 | 79 | 5.495 | −1.5 % |
| 3.364 | 94 | 5.522 | −1.0 % |
| 2.828 | 112 | 5.529 | −0.9 % |
| 2.378 | 133 | 5.541 | −0.7 % |
| 2 | 158 | 5.549 | −0.55 % |
| 1.682 | 187 | 5.561 | −0.33 % |

Order 1.3, 5.589 for no cell size (+0.2 %), uncertainty ±0.7 % with a scatter of 0.1 %: the published
value lies inside. With tolerances a hundred times tighter the 4 and 2.378 mm meshes give the same forces to
five digits. The order of 1.0 given before came from meshes of 11.3 to 5.7 mm, which all had 72 edges on the
cylinder. The schemes are of second order on regular meshes; between first and second is what is
measured here, on triangles.

The pressure at the wall is not what keeps the order down. Vortia takes the one of the cell beside it, as
OpenFOAM does; carrying it to the wall with a least-squares gradient, in the solver and in the forces, left
the error where it was (−1.6, −1.1, −0.9 and −0.7 % on the four coarser meshes), so it was not kept.

Two faults of Vortia came out of this channel, both fixed on 2026-12-30:

- The gradient and the flux were interpolated where the line between two cell centres crosses the face,
  which on triangles is not the face centre. That added about 5 % to the friction whatever the cell size
  (see `docs/VALIDATION.md`).
- A drawn circle was cut every 5 degrees however fine the mesh, so refining converged to the flow around
  a polygon of 72 sides. It is now cut as finely as the cells at the wall; with 4 mm cells a rounder
  cylinder has 0.15 % more drag.

## Reproduce

```sh
VORTIA=path/to/vortia scripts/run_rust.sh 8 16 7 2 6       # 1 minute
VORTIA=path/to/vortia scripts/run_rust.sh 4.36 8.72 7 2 6
VORTIA=path/to/vortia scripts/run_rust.sh 4 8 7 2 6
VORTIA=path/to/vortia scripts/run_rust.sh 3.364 6.727 7 2 6
VORTIA=path/to/vortia scripts/run_rust.sh 2.828 5.657 7 2 6  # 8 minutes on four cores
VORTIA=path/to/vortia scripts/run_rust.sh 2.378 4.757 7 2 6  # 20 minutes on two cores
vortia convergence 4.36=0.29760 4=0.29772 3.364=0.29960 2.828=0.30062 2.378=0.30138
```
