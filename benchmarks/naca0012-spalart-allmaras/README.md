# NACA 0012 airfoil (Spalart–Allmaras and k-ω SST)

| Field | Value |
|---|---|
| Level | Comparison with published results and thin-airfoil theory (not a validation of the mesh) |
| Physics | Steady incompressible RANS, Spalart–Allmaras or k-ω SST, down to the wall or with wall functions |
| Geometry | NACA 0012 (closed trailing edge), chord 1 m, C-grid of six blocks, far field 20 chords, wake 20 chords, with the vortex of its lift on the far field |
| Conditions | U∞ = 1 m/s at the angle of attack, Re = 6 × 10⁶ on the chord, ν̃ = 4ν in the stream |
| Meshes | default 120 × 96 × 40 (30 720 cells, centre of the first cell at y⁺ ≈ 1); with wall functions (y⁺ ≈ 30), fine 120 × 64 × 40 (20 480) and medium 60 × 32 × 20 (5 120) |
| References | NASA Turbulence Modeling Resource, NACA 0012 validation case, CFL3D on 897 × 257 with the far field 500 chords away: [Spalart–Allmaras](https://tmbwg.github.io/turbmodels/naca0012_val_sa.html) and [k-ω SST](https://tmbwg.github.io/turbmodels/naca0012_val_sst.html); and the thin-airfoil lift slope, 2π per radian |
| Vortia API | `vortia new airfoil DIR alpha=…`, `vortia solve`, `vortia airfoil DIR` |

## Acceptance

The test `a_naca_0012_at_five_degrees_follows_thin_airfoil_theory`
(`rust/vortia-cli/tests/verification.rs`) fixed these before its first run, at 5° on the
medium mesh: C_L within 8 % of 2π·α, C_D between 0.008 and 0.016, |C_m| below 0.02 and a
suction peak below C_p = −1.

## Run

```bash
cargo build --release -p vortia-cli          # in rust/
./benchmarks/naca0012-spalart-allmaras/scripts/run_rust.sh /path/to/empty/dir default
./benchmarks/naca0012-spalart-allmaras/scripts/run_rust.sh /path/to/empty/dir sst
```

The default mesh takes between 70 and 170 s per angle on one core. `fine` and `medium` run the
meshes with wall functions.

## Recorded result on the Rust engine (2026-12-31)

C_L, C_D (pressure + viscous) and C_m about the quarter chord, positive nose up. A run stops when
its residuals are down or when the three have moved less than 0.1 % in 300 iterations.

| α | model and mesh | C_L | C_D | C_m | CFL3D C_L | CFL3D C_D |
|---|---|---|---|---|---|---|
| 0° | Spalart–Allmaras, default | 0.0000 | 0.00864 | 0.0000 | 0 | 0.00819 (+5.5 %) |
| 5° | Spalart–Allmaras, default | 0.5484 | 0.00955 | 0.0025 | 2πα = 0.5483 | |
| 10° | Spalart–Allmaras, default | 1.0671 | 0.01320 | 0.0076 | 1.0909 (−2.2 %) | 0.01231 (+7.2 %) |
| 15° | Spalart–Allmaras, default | 1.4812 | 0.02453 | 0.0184 | 1.5461 (−4.2 %) | 0.02124 (+15 %) |
| 0° | k-ω SST, default | 0.0000 | 0.00775 | 0.0000 | 0 | 0.00809 (−4.2 %) |
| 10° | k-ω SST, default | 1.0648 | 0.01189 | 0.0088 | 1.0778 (−1.2 %) | 0.01236 (−3.8 %) |
| 15° | k-ω SST, default | 1.4689 | 0.02231 | 0.0225 | 1.5068 (−2.5 %) | 0.02219 (+0.5 %) |
| 0° | Spalart–Allmaras, wall functions, fine | 0.0000 | 0.00920 | 0.0000 | 0 | 0.00819 (+12 %) |
| 10° | Spalart–Allmaras, wall functions, fine | 1.0589 | 0.01430 | 0.0085 | 1.0909 (−2.9 %) | 0.01231 (+16 %) |
| 15° | Spalart–Allmaras, wall functions, fine | 1.107 | 0.0945 | 0.011 | 1.5461 | separates and does not settle |

### The mesh

At 10° with Spalart–Allmaras, on meshes with the shape of the default one:

| Mesh | Cells | C_L | C_D |
|---|---|---|---|
| 60 × 48 × 20 (y⁺ 2) | 7 680 | 1.0203 | 0.01768 (did not settle in 4 000 iterations) |
| 90 × 72 × 30 (y⁺ 1.33) | 17 280 | 1.0574 | 0.01416 |
| 120 × 96 × 40 (y⁺ 1, the default) | 30 720 | 1.0672 | 0.01321 |
| 180 × 144 × 60 (y⁺ 0.67) | 69 120 | 1.0706 | 0.01284 |

The three finest tend to C_L 1.071 and C_D 0.0127, 1.8 % below and 3.5 % above CFL3D. The grid
convergence index is 0.1 and 1 %, but the observed orders, 4.3 and 3.9, are above the scheme's, so
those margins are optimistic.

### The far field

At 10°, with the vortex of the lift on the far field (`constant/farFieldVortex`) and without it:

| Mesh | Far field | C_L | C_D | C_L without | C_D without |
|---|---|---|---|---|---|
| default | 20 chords | 1.0672 | 0.01321 | 1.0602 | 0.01446 |
| default, with 101 cells across | 45 chords | 1.0667 | 0.01322 | 1.0633 | 0.01380 |
| 48 × 32 × 16, wall functions | 8 chords | 0.9679 | 0.02277 | 0.9586 | 0.02476 |
| 48 × 36 × 20, wall functions | 40 chords | 0.9647 | 0.02282 | 0.9623 | 0.02325 |

The test `an_airfoil_does_not_feel_how_far_its_far_field_is` keeps the last two rows.

Past 50 chords the cases use `reverseLinear` for the pressure equation's coefficient, because with
`linear` the run blew up from some 60 chords on: above mid chord a wide cell of the far field meets
one over a hundred times thinner, and `linear` barely ties their pressures. At 10° on the default
mesh with 112 cells across, 150 chords give C_L 1.0659 and C_D 0.01346. The scheme itself adds
drag, not the distance: 1.7 % at 20 chords on the default mesh (0.01342), and on the 48 × 36 one
8 % at 40 chords (0.02467) and the same at 150 (0.02468). So 20 chords stay the default.

### Before

Until 2026-12-31 the cases held the plain stream on the far field, used wall functions by default
and took `yplus` for the height of the first cell instead of its centre. On the fine mesh C_D was
then 16 % high at 0° and 27 % at 10°, and C_m had the wrong sign.

## What this does and does not show

- With k-ω SST, lift and drag are within 4.2 % of CFL3D from 0 to 15°.
- With Spalart–Allmaras the lift is 2 to 4 % low and **the drag is overpredicted**, by 5 to 7 % up
  to 10° and by 15 % at 15°.
- **Do not use wall functions near the stall**: the flow separates at 15°, where the reference
  does not. Beyond 15° nothing has been compared.
- The pressure along the chord has not been compared with a measurement.
- No OpenFOAM comparison: the same case has not been run there, and OpenFOAM does not read
  `constant/farFieldVortex`.

## What the study found about the solver

`bounded Gauss linearUpwind grad(U)` with an unlimited gradient made the runs diverge at
small angles of attack (the stagnation point sits on the nose, where the mesh turns
quickly). The cases the engine writes use the limited gradient
(`limited cellLimited Gauss linear 1`, `div(phi,U) bounded Gauss linearUpwind limited`),
which converges at every angle above; first-order `upwind` also converges but adds so much
numerical diffusion that C_D reaches 0.024.
