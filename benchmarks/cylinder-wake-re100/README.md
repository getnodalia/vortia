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

## Recorded result (2026-12-30, Linux)

Six meshes whose far cells are always twice those at the walls, largest Courant number 2, 7 s. The
means are over the last whole period of the lift, by when they repeat to the fourth digit.

| Cells at the walls (mm) | Cells | St | Mean C_D | C_L |
|---|---|---|---|---|
| 8 | 7 800 | 0.2922 (−3.2 %) | 3.167 (−0.7 %) | −1.067 to 0.903 |
| 6.727 | 10 376 | 0.2912 (−3.6 %) | 3.163 (−0.8 %) | −0.998 to 0.923 |
| 5.657 | 13 838 | 0.2954 (−2.2 %) | 3.150 (−1.2 %) | −0.948 to 0.923 |
| 4.757 | 18 598 | 0.2981 (−1.3 %) | 3.222 (+1.1 %) | −1.027 to 1.022 |
| 4 | 25 293 | 0.2977 (−1.4 %) | 3.198 (+0.3 %) | −1.014 to 1.041 |
| 2.828 | 46 756 | 0.3006 (−0.4 %) | 3.179 (−0.3 %) | −1.014 to 0.964 |
| FEATFLOW | | 0.3019 | 3.188 | −1.021 to 0.986 |

The target is met on the three finest. What the series says about the error of the finest mesh, by the
least-squares procedure of
[Eça and Hoekstra (2014)](https://www.marin.nl/en/publications/a-procedure-for-the-estimation-of-the-numerical-uncertainty-of-cfd-calculations-based-on-grid-refinement-studies)
(`vortia convergence`):

| | Order | For no cell size | Uncertainty | Scatter about the fit | Difference with the reference |
|---|---|---|---|---|---|
| St | 0.8 | 0.3085 | ±3.8 % | 0.5 % | −0.4 % |
| Mean C_D | none believable | 3.197 | ±9.4 % | 0.8 %, more than from one mesh to the next | −0.3 % |

**The mean drag does not converge regularly on these meshes**: it moves by up to 2.3 % between
neighbours with no trend, and its closeness to the reference on any one of them is partly luck. The time
step is not the reason: with half of it the 8 and 5.657 mm meshes change by 0.04 % in C_D and 0.07 % in
St. Every mesh of triangles is arranged its own way and the flow seems to feel it; that has not been
shown. With 10 / 20 mm the mesh is too coarse for this flow and the lift does not swing about zero.

## The same channel, steady, at Re = 20 (case 2D-1)

Same drawing with `speed=0.2` and no `duration` (`simpleFoam`), against
[FEATFLOW's C_D of 5.5795](https://wwwold.mathematik.tu-dortmund.de/~featflow/en/benchmarks/cfdbenchmarking/flow/dfg_benchmark1_re20.html).
C_D is the force `vortia forces DIR cylinder` prints over ½ Ū² D t, with t = 10 mm.

| Cells at the walls (mm), twice that far away | C_D | Difference |
|---|---|---|
| 11.314 | 5.337 | −4.3 % |
| 8 | 5.420 | −2.9 % |
| 5.657 | 5.472 | −1.9 % |
| 4 | 5.495 | −1.5 % |
| 2.828 | 5.529 | −0.9 % |
| 2 | 5.549 | −0.55 % |

Order 1.0, 5.593 for no cell size (+0.24 %), uncertainty ±1.1 % with a scatter of 0.1 %: the published
value lies inside. The schemes are of second order on regular meshes and this is of first; why has not
been found. Reading the wall pressure with an extrapolated gradient instead of the cell's value made
every mesh worse, so the reading of the forces is not the reason.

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
VORTIA=path/to/vortia scripts/run_rust.sh 5.657 11.314 7 2 6
VORTIA=path/to/vortia scripts/run_rust.sh 4 8 7 2 6
VORTIA=path/to/vortia scripts/run_rust.sh 2.828 5.657 7 2 6  # 8 minutes on four cores
vortia convergence 8=0.29220 6.727=0.29117 5.657=0.29538 4.757=0.29811 4=0.29773 2.828=0.30062
```
