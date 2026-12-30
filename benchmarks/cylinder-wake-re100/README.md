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
`a_cylinder_sheds_vortices_at_the_published_pace` runs the first row of the table on every change with
wider bands, 5 % for the Strouhal number and 3 % for the mean drag, chosen after seeing its result.

## Recorded result (2026-12-30, Linux, one core a run)

| Cells at the walls / far (mm) | Cells | Largest Courant | Averages over | St | Mean C_D | C_D | C_L |
|---|---|---|---|---|---|---|---|
| 8 / 16 | 7 800 | 4 | 3 to 4.5 s | 0.2926 (−3.1 %) | 3.173 (−0.5 %) | 3.141 to 3.206 | −1.078 to 0.916 |
| 5 / 15 | 16 934 | 2 | 4 to 7 s | 0.2983 (−1.2 %) | 3.159 (−0.9 %) | 3.127 to 3.187 | −0.937 to 0.937 |
| 4 / 8 | 25 332 | 2 | 4 to 7 s | 0.2986 (−1.1 %) | 3.183 (−0.2 %) | 3.146 to 3.215 | −1.073 to 0.968 |
| 3 / 6 | 42 122 | 2 | 4 to 7 s | 0.3003 (−0.5 %) | 3.177 (−0.4 %) | 3.144 to 3.208 | −0.991 to 0.969 |
| FEATFLOW | | | | 0.3019 | 3.188 | 3.157 to 3.220 | −1.021 to 0.986 |

The target is met on the three finer meshes. The Strouhal number approaches the reference as the
cells shrink; the drag and the lift do not do so evenly, so **this is not a grid-convergence study and
no order or GCI is claimed**. The far cells and the Courant number change between rows too. With
10 / 20 mm the lift swings about 0.16 instead of about zero and the drag reads 6.5 % low: that mesh is
too coarse for this flow.

## The same channel, steady, at Re = 20 (case 2D-1)

Same drawing with `speed=0.2` and no `duration` (`simpleFoam`), against
[FEATFLOW's C_D of 5.5795](https://wwwold.mathematik.tu-dortmund.de/~featflow/en/benchmarks/cfdbenchmarking/flow/dfg_benchmark1_re20.html).
C_D is the force `vortia forces DIR cylinder` prints over ½ Ū² D t, with t = 10 mm.

| Cells at the walls / far (mm) | C_D | Difference |
|---|---|---|
| 10 / 20 | 5.325 | −4.6 % |
| 5 / 10 | 5.483 | −1.7 % |
| 4 / 8 | 5.500 | −1.4 % |
| 2.5 / 5 | 5.533 | −0.8 % |

Before 2026-12-30 the same meshes gave +3.5, +1.4, +3.0 and +2.1 %, without settling. The gradient and
the flux were interpolated where the line between two cell centres crosses the face, which on triangles
is not the face centre, and that added about 5 % to the friction whatever the cell size (see
`docs/VALIDATION.md`, 2026-12-30). On the coarser wake meshes that error happened to cancel another.

## Reproduce

```sh
VORTIA=path/to/vortia scripts/run_rust.sh 8 16 4.5 4 3     # 20 s
VORTIA=path/to/vortia scripts/run_rust.sh 5 15 7 2 4       # minutes
VORTIA=path/to/vortia scripts/run_rust.sh 4 8 7 2 4
VORTIA=path/to/vortia scripts/run_rust.sh 3 6 7 2 4        # the better part of an hour
```
