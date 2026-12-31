# NACA 0012 airfoil (Spalart–Allmaras, wall functions)

| Field | Value |
|---|---|
| Level | Comparison with published results and thin-airfoil theory (not a validation of the mesh) |
| Physics | Steady incompressible RANS, Spalart–Allmaras, Spalding wall function |
| Geometry | NACA 0012 (closed trailing edge), chord 1 m, C-grid of six blocks, far field 20 chords, wake 20 chords |
| Conditions | U∞ = 1 m/s at the angle of attack, Re = 6 × 10⁶ on the chord, ν̃ = 4ν in the stream |
| Meshes | medium 60 × 32 × 20 (5 120 cells), fine 120 × 64 × 40 (20 480 cells); centre of the first cell at y⁺ ≈ 30 |
| References | NASA Turbulence Modeling Resource, NACA 0012 validation case, CFL3D with Spalart–Allmaras (α = 0: C_D = 0.00819; α = 10: C_L = 1.0909, C_D = 0.01231), and the thin-airfoil lift slope 2π per radian |
| Vortia API | `vortia new airfoil DIR alpha=…`, `vortia solve`, `vortia airfoil DIR` |

## Acceptance

The test `a_naca_0012_at_five_degrees_follows_thin_airfoil_theory`
(`rust/vortia-cli/tests/verification.rs`) fixed these before its first run, at 5° on the
medium mesh: C_L within 8 % of 2π·α, C_D between 0.008 and 0.016, |C_m| below 0.02 and a
suction peak below C_p = −1.

## Run

```bash
cargo build --release -p vortia-cli          # in rust/
./benchmarks/naca0012-spalart-allmaras/scripts/run_rust.sh /path/to/empty/dir medium
./benchmarks/naca0012-spalart-allmaras/scripts/run_rust.sh /path/to/empty/dir fine
```

The medium mesh takes about 10 s per angle on one core; the fine one a few minutes.

## Recorded result on the Rust engine (2026-12-31)

C_L, C_D (pressure + viscous) and C_m about the quarter chord, positive nose up, at the iteration
where the run stopped (residual control, or the 4 000-iteration limit at 0°, at 12° on the medium
mesh and at 5° on the wall-resolved one). "To the wall" is the fine mesh with 96 cells across and
the first cell at y⁺ ≈ 1: `vortia new airfoil DIR cells-normal=96 yplus=1`.

| α | mesh | C_L | C_D | C_m | Reference |
|---|---|---|---|---|---|
| 0° | medium | 0.0000 | 0.01003 | 0.0000 | C_D 0.00819 (+22 %) |
| 0° | fine | 0.0000 | 0.00920 | 0.0000 | C_D 0.00819 (+12 %) |
| 0° | to the wall | 0.0000 | 0.00866 | 0.0000 | C_D 0.00819 (+6 %) |
| 2° | medium | 0.2184 | 0.01022 | 0.0012 | 2πα = 0.2193 (−0.4 %) |
| 5° | medium | 0.5365 | 0.01175 | 0.0042 | 2πα = 0.5483 (−2.2 %) |
| 5° | fine | 0.5422 | 0.01052 | 0.0027 | 2πα = 0.5483 (−1.1 %) |
| 5° | to the wall | 0.5447 | 0.00989 | 0.0024 | 2πα = 0.5483 (−0.7 %) |
| 8° | medium | 0.8350 | 0.01518 | 0.0090 | 2πα = 0.8773 (−4.8 %) |
| 10° | medium | 1.0084 | 0.01926 | 0.0141 | C_L 1.0909 (−7.6 %) |
| 10° | fine | 1.0520 | 0.01552 | 0.0083 | C_L 1.0909 (−3.6 %); C_D 0.01231 (+26 %) |
| 10° | to the wall | 1.0602 | 0.01446 | 0.0074 | C_L 1.0909 (−2.8 %); C_D 0.01231 (+17 %) |
| 12° | medium | 0.5194 | 0.07319 | −0.0570 | separated, which the finer meshes are not |
| 12° | fine | 1.2327 | 0.01931 | 0.0122 | none recorded |
| 15° | to the wall | 1.4748 | 0.02667 | 0.0181 | C_L above 1.5 |

Until 2026-12-31 the `yplus` setting was the height of the first cell, so its centre, where the
wall function works, sat at half of it; it is the centre now. The figures recorded on 2026-11-25
(C_D +16 % at 0° and +27 % at 10° on the fine mesh) were with the old meaning, and their C_m had
the wrong sign.

## What this does and does not show

- The lift slope agrees with thin-airfoil theory and with the reference at 10° to −4 % on the
  fine mesh and −3 % down to the wall.
- **The drag is overpredicted**: by 12 to 26 % with a wall function on the fine mesh, by 6 to 17 %
  down to the wall.
- **Use a mesh down to the wall near the stall.** With wall functions the medium mesh separates at
  12°, and at 15° in the earlier study; the wall-resolved one stays attached at 15°, like the
  reference. Beyond 15° nothing has been compared.
- These meshes are not a grid-convergence study; there is no GCI here.
- No OpenFOAM comparison: the same case has not been run in `simpleFoam`.

## What the study found about the solver

`bounded Gauss linearUpwind grad(U)` with an unlimited gradient made the runs diverge at
small angles of attack (the stagnation point sits on the nose, where the mesh turns
quickly). The cases the engine writes use the limited gradient
(`limited cellLimited Gauss linear 1`, `div(phi,U) bounded Gauss linearUpwind limited`),
which converges at every angle above; first-order `upwind` also converges but adds so much
numerical diffusion that C_D reaches 0.024.
