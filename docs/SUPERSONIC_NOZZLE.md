# Supersonic nozzle from a drawing

A drawing of the half section of a nozzle, with its axis on y = 0, becomes an axisymmetric
compressible case that runs on Vortia's own density-based solver with no manual steps:

```sh
vortia new region case nozzle.dxf total-pressure=2e6 total-temperature=600 back-pressure=30000 cell-size=2
vortia solve case
```

`vortia new region` takes this route when the drawing has an edge (a DXF layer) named `axis`.
The other edges it needs are `inlet` and `outlet` (or `exit`); every other edge is a wall, whatever
its name. A drawing with no `axis` edge is still a planar drawn region, as before.

| Setting | Meaning | Default |
|---|---|---|
| `total-pressure`, `total-temperature` | stagnation state at the inlet, Pa and K | 1e6, 300 |
| `back-pressure`, `back-temperature` | static pressure at the outlet and the temperature of anything flowing back in, Pa and K | 101325, 300 |
| `mol-weight`, `cp` | the gas: g/mol and J/(kg K) | 28.966, 1006.43 (air) |
| `cell-size` | triangle size, mm | 5 |
| `wedge-angle` | angle of the sector that is meshed, degrees | 5 |
| `iterations` | pseudo-time steps | 20000 |
| `order` | `second` (Minmod, Kurganov's flux) or `first` (upwind, HLLC), which smears more and is there to be compared with a solution made with it | `second` |
| `exterior` | `yes` also meshes the air the nozzle blows into | `no` |
| `physics` | `potential` (no friction) or `rans` (Spalart-Allmaras with wall functions); `rans` needs `exterior=yes` | `potential` |
| `exterior-length`, `exterior-height` | how far that air reaches downstream of the exit, and from the axis, in exit radii | 20, 12 |
| `far-cell-size` | triangle size far from the walls, mm | 5 times `cell-size` |
| `viscosity`, `conductivity` | of the gas with friction, Pa s and W/(m K), constant | 1.7894e-5, 0.0242 |

## What it writes

- A triangle mesh revolved into a wedge about the x axis, with patches `inlet`, `outlet`, `wall`
  and the two wedge faces.
- Inlet with total pressure and total temperature; outlet that fixes the back pressure where the
  flow leaves subsonic and extrapolates where it leaves supersonic; slip walls (inviscid).
- An initial field that is the quasi-one-dimensional isentropic solution through the area of each
  section: supersonic after the throat when the back pressure lets the nozzle choke, with a normal
  shock where the back pressure holds one inside the divergent, subsonic everywhere when the nozzle
  does not choke. An impulsive start from the uniform back state does not work on
  this solver (it stops with a non-physical state), which is why the case is never written that way.
- `vortiaCentralFoam` settings (Kurganov fluxes, local time stepping with the implicit step, no
  swirl, and `freezeLimiters 2000`, explained below).
- `quasi1d.json`: the reference the run is compared with (γ, throat and outlet radius, whether it
  chokes, the section of the shock inside over the throat's or `null`, outlet Mach, pressure and temperature, mass flow for the full nozzle and for the wedge).

With `exterior=yes` the box of air begins at the exit's plane, because the outside of the nozzle is not drawn, and the
exit has to be one upright line from the axis to the lip. The box is open on every side (`farfield` and `outlet`) and
starts still, at the back pressure and temperature, with the jet laid out to the outlet. The cells grow by a tenth of
their distance to the lip. The conditions and settings are those of `vortia new fluent`.

A drawing that cannot be a nozzle is refused with the reason: more than one outline, an axis off
y = 0, geometry below the axis, or no inlet or outlet.

## Measured

Mass flow through the wedge at the end of the run (`massOutgoing` in `vortia-convergence.json`)
against the quasi-one-dimensional value in `quasi1d.json`:

| Case | Cells | Vortia | Quasi-1D | Difference | Iterations to converge |
|---|---|---|---|---|---|
| `examples/supersonic-nozzle` (air, 2 MPa, 600 K, 30 kPa), 4 mm | 764 | 0.05399 kg/s | 0.05758 | −6.2 % | 2550 |
| same, 2 mm | 2064 | 0.05478 | 0.05758 | −4.9 % | 2550 |
| same, 1 mm | 5568 | 0.05419 | 0.05758 | −5.9 % | 3150 |
| practice drawing (MW 24, γ 1.30, 3.81 MPa, 2900 K, 10 kPa), 8 mm | 2117 | 0.1588 | 0.1761 | −9.8 % | 2450 |
| same, 4 mm | 5670 | 0.1583 | 0.1761 | −10.1 % | 2800 |

Measured with Vortia 0.39.0 on Linux. Every run meets the solver's convergence criterion and stops by
itself; up to 0.38.0 none did and each used its 20 000 iterations. The 2 mm case takes 7 s.

The global mass imbalance of every run is below 1e-4. The deficit barely moves with the mesh,
which points to the two-dimensional flow at a sharp-cornered throat (a discharge coefficient below
one) rather than to discretisation, but **that has not been checked against another solver**, so
it is reported here as an open difference, not as a validated result. An earlier case on the
practice drawing whose wall went through smoothed stations gave 0.1757 to 0.1761 kg/s, within
0.3 % of the quasi-1D value.

### A shock inside the nozzle

The same example with a back pressure that pushes the shock into the divergent. The place of the shock
is the radius of the section where the mean Mach number falls through 1:

| Back pressure | Cells | Radius at the shock, Vortia | Quasi-1D | Exit pressure, Vortia |
|---|---|---|---|---|
| 0.7 MPa | 4 mm | 37.7 mm | 38.6 mm | 0.696 MPa |
| 0.7 MPa | 2 mm | 37.9 | 38.6 | 0.698 |
| 1.3 MPa | 4 mm | 26.8 | 27.5 | 1.297 |
| 1.3 MPa | 2 mm | 26.6 | 27.5 | 1.299 |

Until 0.38.0 the case started supersonic up to the exit, and a supersonic exit never learns what the
pressure outside is: at 0.7 MPa the run went on as if the outside were empty, and at 1.3 MPa it stopped with an
error. There is no wall friction here, so the shock does not detach the flow as in a real nozzle.

## Why these runs converge now

Slope limiters answer to the last digits of the field they limit, so a run that is as good as steady goes
on trading a small imbalance between cells. `freezeLimiters N;` in `controlDict` lets each limiter
close but not open again after iteration `N`. It needs `implicit yes`.

- In the example (4 mm) the sum of the cells' mass imbalance falls from 4.6 % of the flow to 0.01 %.
- It limits a little more: against the run with free limiters pressure changes by 0.3 % on average and
  2.6 % in the worst cell.
- When it starts hardly matters: starting at 2000 or at 8000 changes the pressure by 0.03 % on average.
- `N` counts the iterations of the case, not those since it was last continued. Up to 0.39.0 a run that
  was stopped and continued let the limiters go again for another `N` iterations, and lost the balance it had.
- How far each limiter has closed is saved with every written time, in `TIME/uniform/heldLimiters`, so a run that is
  stopped and continued is the same as one that is not. Without that file, or with other `reconstruct` schemes or
  another mesh, the hold begins again from the limiters of the first step.
- Keeping the exact values of one iteration instead was tried and dropped: with a shock and 2 mm cells the
  run blows up some two thousand iterations later.

## The report

```sh
vortia nozzle case                       # writes case/postProcessing/nozzle/TIME/
vortia nozzle case results time=6000 ambient=20000 reference=Exit_pressure.csv
```

| File | What it holds |
|---|---|
| `index.html` | Everything below in one page that needs no other file |
| `exit.csv`, `axis.csv` | Pressure, temperature, speed and Mach number by cell, across the exit and along the axis |
| `axis-theory.csv` | The one-dimensional theory along the same walls, when the gas leaves faster than sound |
| `exit-*.svg`, `axis-*.svg` | A chart of each quantity; the pressure along the axis by powers of ten |
| `map-*-nozzle.svg`, `map-*-jet.svg` | A map of each quantity, of the nozzle and of the jet |
| `nozzle.json` | Mass flow, thrust, specific impulse, exit averages and the differences, sealed; `vortia compare` reads it |

- **The exit is where the wall ends** and the throat where it is narrowest. `exit=X` (m) puts the exit elsewhere along the wall.
- **The thrust** needs the pressure around the nozzle: it is read from the gas beside the exit, or given with `ambient=PA`. The thrust in a
  vacuum is always written.
- **`reference=FILE.csv`**, as many times as needed, reads a chart exported from Ansys CFD-Post across the exit (`Y [ m ]`) or along the axis
  (`X [ m ]`) of pressure (Pa), temperature (K), velocity (m s^-1) or Mach number. What it holds is read from its columns, not from its
  name.
- It reads an axisymmetric case about the x axis of a perfect gas with a constant Cp, and says whether the solver declared it converged.
- Each value is that of a cell, not interpolated: a profile shows the steps of the mesh.

## Limits

- **The air around the nozzle takes far longer to settle than the nozzle.** With friction the nozzle is steady after
  some 2000 iterations and the jet is not after 5000. Without friction (`physics=potential exterior=yes`) the air goes
  in and out of the box for ever, and one run of three stopped with an error at iteration 3133. For a nozzle without friction
  leave the air out: a supersonic exit does not feel it, and the run is declared converged.
- With friction there is no layer of thin cells at the walls: the wall functions work from the first triangle, whose size is
  `cell-size`. Repeat with smaller cells before using the friction losses.
- The walls are adiabatic, smooth and still, and the gas has constant properties.
- **A nozzle that does not choke is not resolved.** With the example at 1.99 MPa outside, Vortia gives
  0.0106 kg/s with 4 mm cells, 0.0142 with 2 mm and 0.0192 with 1 mm, and theory 0.0503. The flow is
  slow and the scheme's own losses are as large as the pressure that drives it. Such a run can still be
  declared converged, on its mesh. `vortia new region` warns when it writes one. Close to that limit it also
  happens with a shock just past the throat: 0.0339 kg/s against 0.0576 at 1.95 MPa.
- `vortia balance` cannot read the run (no flux field is written); take the mass flow from
  `vortia nozzle`. `vortia patch case outlet p` gives the boundary value (the back
  pressure), not the flow's: `vortia nozzle` reads the cells at the exit.
- Nothing here has been run on macOS or Windows.
