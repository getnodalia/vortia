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

## What it writes

- A triangle mesh revolved into a wedge about the x axis, with patches `inlet`, `outlet`, `wall`
  and the two wedge faces.
- Inlet with total pressure and total temperature; outlet that fixes the back pressure where the
  flow leaves subsonic and extrapolates where it leaves supersonic; slip walls (inviscid).
- An initial field that is the quasi-one-dimensional isentropic solution through the area of each
  section: supersonic after the throat when the back pressure lets the nozzle choke, subsonic
  everywhere when it does not. An impulsive start from the uniform back state does not work on
  this solver (it stops with a non-physical state), which is why the case is never written that way.
- `vortiaCentralFoam` settings (Kurganov fluxes, local time stepping, no swirl).
- `quasi1d.json`: the reference the run is compared with (γ, throat and outlet radius, whether it
  chokes, outlet Mach, pressure and temperature, mass flow for the full nozzle and for the wedge).

A drawing that cannot be a nozzle is refused with the reason: more than one outline, an axis off
y = 0, geometry below the axis, or no inlet or outlet.

## Measured

Mass flow through the wedge at the end of the run (`massOutgoing` in `vortia-convergence.json`)
against the quasi-one-dimensional value in `quasi1d.json`:

| Case | Cells | Vortia | Quasi-1D | Difference |
|---|---|---|---|---|
| `examples/supersonic-nozzle` (air, 2 MPa, 600 K, 30 kPa), 4 mm | 764 | 0.05399 kg/s | 0.05758 | −6.2 % |
| same, 2 mm | 2064 | 0.05478 | 0.05758 | −4.9 % |
| practice drawing (MW 24, γ 1.30, 3.81 MPa, 2900 K, 10 kPa), 8 mm | 2117 | 0.1588 | 0.1761 | −9.8 % |
| same, 4 mm | 5670 | 0.1590 | 0.1761 | −9.7 % |

The global mass imbalance of every run is below 1e-4. The deficit barely moves with the mesh,
which points to the two-dimensional flow at a sharp-cornered throat (a discharge coefficient below
one) rather than to discretisation, but **that has not been checked against another solver**, so
it is reported here as an open difference, not as a validated result. An earlier case on the
practice drawing whose wall went through smoothed stations gave 0.1757 to 0.1761 kg/s, within
0.3 % of the quasi-1D value.

## Limits

- Inviscid only: slip walls, no turbulence model. The viscous Spalart-Allmaras cases of the Ansys
  practice are not produced by this command yet.
- The domain is the nozzle alone: no exterior region for the plume, so an over- or
  under-expanded jet outside the nozzle is not simulated.
- The automatic convergence monitor does not declare these runs converged. The field change
  between samples stays at 2 to 5 % (a limit cycle of the explicit scheme) and the run ends at its
  iteration limit with status `limit`. Mass flow is steady long before that.
- `vortia balance` cannot read the run (no flux field is written); take the mass flow from
  `vortia-convergence.json`. `vortia patch case outlet p` gives the boundary value (the back
  pressure), not the flow's: sample just inside the exit with `vortia sample`.
- A normal shock inside the divergent part (a back pressure high enough to push it in) has not
  been tested.
- Nothing here has been run on macOS or Windows.
