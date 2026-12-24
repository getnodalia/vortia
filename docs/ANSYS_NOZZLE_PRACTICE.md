# The Ansys nozzle practice in Vortia: what is reproduced

State on 2026-12-23, after Vortia 0.41.0. The practice is a Workbench project with six solved Fluent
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
- **The six solved cases and the drawing are two different nozzles.** The cases' has a throat of 54.58 mm in radius and an exit of
  158.9 mm at 2.50 MPa and 2800 K; the drawing's, 39.89 and 200.93 mm for 3.81 MPa and 2900 K. What is said below against Fluent is about
  the first. The second is in the section "The drawn nozzle of 3.81 MPa".

## What Vortia does today

| Step | State | Evidence |
|---|---|---|
| Open the Workbench project and list its cases and conditions | Works | `vortia workbench PROJECT.wbpj` |
| Read Fluent's mesh and write it as a wedge | Works | `vortia fluenttofoam -wedge 5 X.cas.h5 DIR`: 69 558 cells |
| Read Fluent's solved cell data for comparison | Works | `vortia workbench --export-table CAS DAT OUT.csv` |
| Drawn nozzle with friction and the air it blows into | Runs from the DXF with one command; the nozzle settles, the jet does not in the iterations tried | `vortia new region ... exterior=yes physics=rans`, section "The drawn nozzle of 3.81 MPa" |
| Nozzle alone, inviscid, from a drawing with an axis | Works, mass flow 5 to 10 % under the quasi-1D value. In the practice's nozzle Fluent's own is 4.5 % under, and Vortia's the same | [`SUPERSONIC_NOZZLE.md`](SUPERSONIC_NOZZLE.md) |
| Inviscid case on Fluent's own mesh (30 kPa): inside the nozzle | Agrees with Fluent cell by cell with first-order reconstruction: pressure 0.4 %, temperature 0.3 %, Mach 0.004 (volume-weighted mean difference over the 4588 nozzle cells) | run of 2026-12-17 below |
| Same case: jet and exterior region | **Not reproduced** | run of 2026-12-17 below |
| A runnable compressible case straight from the Fluent case, with its conditions | Works for this kind of case (axisymmetric, one ideal gas with constant properties, inviscid, Spalart-Allmaras or, asked for by name, k-omega SST, pressure inlets and outlets, walls) | `vortia new fluent DIR X.cas.h5 [X.dat.h5]`, section below |
| Viscous case (Spalart-Allmaras, 30 kPa) started from Fluent's own solution | Vortia keeps it: after 1000 iterations the exterior differs by 0.1 % in pressure and 0.5 % in temperature, the jet by 1.9 % and 1.0 %; it drifts slowly after that and is not declared converged | section below |
| Viscous cases from Vortia's own start | **Close, not converged**. The jet crosses the domain at 20, 30 and 40 kPa without a rejected step. With 0.39.1, the jet is 7.9, 5.8 and 4.7 % from Fluent in pressure and 2.7, 3.6 and 4.2 % in temperature at 7000 iterations. The nozzle is 0.7 % from Fluent in pressure and the exterior 0.1 to 0.2 % (its temperature 3.3 to 6.6 %). Earlier versions left the jet 20 to 29 % off at 12 000 iterations. Past 2.4 m Fluent's stored solution does not satisfy the turbulence model's balance, so it is not a steady reference there | section "The practice with the axis free" |
| Viscous cases at 20 and 40 kPa | Made from Fluent's files and continued from Fluent's solution for 1000 iterations: nozzle p 0.6 %, T 0.9 %; exterior p 0.1 and 0.2 %, T 0.3 %; jet p 2.7 %, T 1.3 and 1.7 % (one and two rejected steps, recovered). | hand runs of 2026-12-18 to 22, Linux |
| Convergence declared by the solver | Not reached by any practice run: the solver has a monitor (`vortia-convergence.json`) and every run ends at the iteration limit. At 40 kPa from its own start, at 9000 iterations, the global mass imbalance is 0.02, the local one 0.08 and the field change 0.87 (tolerance 0.001 each); before 0.39.0 they were 0.60, 1.13 and 0.35 at 12 000 | `vortia-convergence.json`, status `checking` then `limit` |
| Exit and axis profiles, contours, thrust and mass flow, next to the practice's own charts | Works: one command writes the CSV files, the charts, the maps and a page with all of them, and reads the charts CFD-Post saved to put them side by side | `vortia nozzle CASE reference=CHART.csv`, section "The report, and what it uncovered" |
| The same from the application window | Not done for the axisymmetric compressible case | — |

So the whole practice **cannot yet be called repeated in Vortia**. The Fluent case opens as a Vortia case and runs
from Vortia's own start to a flow close to Fluent's, but no case is declared converged, the far jet is still
faster than Fluent's, and the application window has no page for it.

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

## The reference itself (checked 2026-12-18)

Fluent's inviscid 30 kPa case is not a converged solution: its residuals stay between 1e-2 and
1e-1 from iteration 7512 to the last one, 12 445. Its exterior is a snapshot of a flow that was
still moving, so the cell-by-cell differences of the table above outside the nozzle are not all
Vortia's. Fluent's viscous 30 kPa case does converge (residuals between 2e-4 and 1e-3 and falling
at iteration 5363) and is the reference used from here on. It stopped at Fluent's default criterion,
though, and its far jet was not steady yet: see "Where the jet's difference comes from" below.

## The Fluent case as a Vortia case (2026-12-18, Vortia 0.34.0, Linux)

`vortia new fluent DIR FFF-1.cas.h5 FFF-1-05363.dat.h5` reads the case's models, gas and zone
conditions and writes the case: the mesh as a 5° wedge, the inlet at its total pressure and
temperature, the far field (a pressure inlet at a lower total pressure) as still gas open both
ways, the outlet at its pressure where the gas leaves below the speed of sound, no-slip adiabatic
walls with wall functions and Spalart-Allmaras, and Fluent's saved pressure, temperature, velocity
and turbulent viscosity as the start. `fluent-import.json` records what each zone became. What the
solver would not solve as the case states it (planar or 3D, transient, another turbulence model,
a gas that is not ideal or has properties that are not constant, a zone type not listed) is
refused with the reason. The wall's own thermal condition is not read: walls are adiabatic.

Viscous 30 kPa case continued from Fluent's solution, against Fluent's cells (volume-weighted mean
difference):

| Iterations in Vortia | Nozzle (4588 cells) | Jet, r < 0.2 m (18 002 cells) | Exterior (46 968 cells) |
|---|---|---|---|
| 1000 | p 0.6 %, T 0.9 %, Mach 0.028 | p 1.9 %, T 1.0 %, Mach 0.038 | p 0.1 %, T 0.5 %, Mach 0.002 |
| 3000 | p 0.7 %, T 1.1 %, Mach 0.038 | p 1.9 %, T 1.5 %, Mach 0.056 | p 0.1 %, T 1.2 %, Mach 0.004 |
| 5000 | p 0.7 %, T 1.1 %, Mach 0.038 | p 2.0 %, T 1.7 %, Mach 0.065 | p 0.1 %, T 1.9 %, Mach 0.006 |

No step was rejected. The solution stays close to Fluent's, so the two programs' steady states are
near each other, but the temperature outside keeps drifting slowly and the run's own check does
not call it converged (mass in and out of the domain differ by about 4 % at iteration 5700).

The same case from Vortia's own start (quasi-1D nozzle, exterior at rest, conditions by hand
before the command existed): 7000 iterations with two rejected steps and no failure, but at 4500
the exterior differs from Fluent by 8.2 % in pressure and 9.4 % in temperature and the jet by
22.6 % and 22.0 %, still changing. The explicit scheme with local time steps is slow to flush the
starting transient out of the exterior.

Without the data file, 0.34.0 started the gas at rest with the inlet's state blended in beside
the inlet. Those runs were only taken to 3000 iterations then. Taken further, the viscous case
**stopped at iteration 3296** (3598 with a Courant number of 0.45) with "no positive conservative
update": see the next section.

## The start from Vortia's own field (2026-12-18, Vortia 0.34.1, Linux)

Why the run stopped: the error now names the cell, and it was a cell on the far-field boundary
(x 1.57 m, r 2.15 m) at 0.25 Pa. The wave of the start left through the far field, whose velocity
condition kept the outgoing speed of the cell whatever its pressure, so the cell went on emptying.
The far field now has its own condition (`farFieldCharacteristicVelocity`): the gas leaves only as
fast as the pressure outside allows, and comes back in when the cell is below it. With it, the same
start ran 9000 iterations with no step given up. Started from Fluent's solution, the case stays
where it stayed before (3000 iterations: nozzle p 0.7 %, T 1.1 %; jet p 1.9 %, T 1.5 %; exterior
p 0.1 %, T 1.2 %, the same figures as the table above).

That start from rest does not reach Fluent's solution, though. The first wave empties the
exterior, the jet opens wide into the low pressure and goes out through the top boundary above
the speed of sound, and the run stays there: at 5000, 7000 and 9000 iterations the median pressure
outside is 19 kPa instead of 30 kPa (exterior p 39 %, 41 %, 43 % from Fluent).

So the command now writes another start: Laplace's equation gives each cell the inlet's share (1
beside the driving inlet, 0 beside the other open boundaries; it falls where the passage is
narrow), the inlet's gas is expanded without loss to the pressure of its share and moves down it,
and cells where the share is under 2 % are gas at rest. On this case that is close to the
quasi-1D nozzle flow (exit: 35 kPa and 2280 m/s against 30.2 kPa) into still surroundings, with no
first wave of the whole pressure ratio. Viscous 30 kPa case from that start, against Fluent's
cells:

| Iterations | Nozzle | Jet, r < 0.2 m | Exterior |
|---|---|---|---|
| 1000 | p 8.5 %, T 2.7 % | p 32.6 %, T 65.3 % | p 13.0 %, T 10.8 % |
| 3000 | p 1.7 %, T 1.4 % | p 50.6 %, T 59.3 % | p 15.8 %, T 12.5 % |
| 5000 | p 0.9 %, T 1.0 % | p 28.6 %, T 54.9 % | p 19.0 %, T 13.4 % |
| 6000 | p 0.7 %, T 1.1 % | p 26.0 %, T 54.1 % | p 20.8 %, T 14.0 % |

No step was rejected, and the nozzle reaches the same agreement as the run continued from Fluent.
The jet and the exterior do **not**: at 3000 iterations the jet has slowed to 600 m/s two metres
from the inlet and to under 100 m/s before the outlet, where Fluent's still moves at Mach 3, the
gas it brings turns outwards, and the exterior moves away from Fluent's state instead of towards
it. The earlier hand-made start (quasi-1D nozzle, exterior at rest) behaved the same way, more
slowly (exterior p 7.0 % at 3000, 8.2 % at 4500).

What this says: with local time steps each wave crosses about one cell every five iterations
whatever the cell's size, so the head of the jet takes thousands of iterations to cross the fine
cells of its path while the coarse exterior reacts at once, and the explicit march settles in a
state that is not the one Fluent's implicit solver finds and that Vortia itself holds when started
there. A better starting field does not fix that. The steady compressible solver needs an implicit
step (or a time-accurate start it can afford), which is the next cycle.

Raising the inlet's total pressure in stages from the ambient value (factors of 2 and of 1.2,
restarting each time) was also tried: the restart fails at once at the inlet. Not followed up.

## The implicit step (2026-12-18, Vortia 0.35.0, Linux)

`vortiaCentralFoam` has an implicit step: with `implicit yes` in `controlDict`, each step's change
goes through a lower-upper sweep over the cells (LU-SGS, matrix-free), which lets `maxCo` pass 1.
The change of a cell in one step is kept within a fifth of its density and of its internal energy;
without that bound the practice case degenerated at any Courant number tried. On a duct with an
exact solution (the area-Mach relation, `rho_central_nozzle.rs`), from a start whose pressure is
5 % off, the implicit march at `maxCo 5` reaches in 400 iterations the flow the explicit march at
`maxCo 0.2` reaches in 6000 (largest Mach error 0.85 % both), where the explicit one is still
2.1 % off at 400.

`vortia new fluent` without a data file now writes (until 0.39.0, which writes `maxCo 2`) `maxCo 5; implicit yes; maxDiffusionCo 5`. The
viscous 30 kPa case from Vortia's own start, with those controls, against Fluent's cells (hand
runs, about 2.3 iterations a second):

| Iterations | Nozzle | Jet, r < 0.2 m | Exterior | Axial speed on the axis at 2.0, 2.5, 3.0 m |
|---|---|---|---|---|
| 1500 | p 0.9 %, T 2.0 % | p 21.2 %, T 33.9 % | p 3.1 %, T 11.4 % | |
| 3000 | p 0.9 %, T 2.0 % | p 10.6 %, T 26.2 % | p 1.0 %, T 10.2 % | 658, 443, 229 m/s |
| 6000 | p 0.9 %, T 2.0 % | p 9.6 %, T 17.9 % | p 1.2 %, T 13.8 % | 2327, 752, 378 m/s |
| 9000 | p 0.9 %, T 2.0 % | p 9.9 %, T 15.6 % | p 1.0 %, T 18.0 % | 2322, 1064, 536 m/s |
| Fluent | | | | 2285, 2334, 2012 m/s |

No step was rejected in 9000 iterations, and the exterior keeps its pressure: 1 % from Fluent
where the explicit march was 21 % off and moving away (median pressure outside 29.7 kPa against
29.99 kPa). The jet is still **not** reproduced. It reaches Fluent's speed two metres from the
inlet and grows more slowly after that: at this rate it would take tens of thousands of
iterations to reach the outlet, and the exterior's temperature moves away meanwhile (hot gas of
the unfinished jet mixes outwards). The nozzle's temperature is 2.0 % from Fluent, against 1.1 %
with the explicit march.

What holds the jet back: past two metres the eddy viscosity of the run is three to seven times
Fluent's (largest value at 3.5 m: 5.4 Pa s against 0.83 Pa s), left by the start of the jet. The
viscous work is still taken explicitly, so the step of those cells is bound by `maxDiffusionCo`
to about a microsecond, and the excess is carried out at half a millimetre an iteration. Other
settings were tried and are worse: `maxDiffusionCo 50` (with or without a looser linear solve)
and `maxCo 10` have rejected steps and move the jet back, and `maxDiffusionCo 0.1` leaves the jet
near 1.2 m and the exterior 8.6 % off at 4000 iterations. Taking the viscous work into the sweep
with a viscous term on the energy's diagonal was tried too: the energy went below its minimum at
every step, so it was not kept.

Continued from Fluent's solution, the implicit step holds it only with the small diffusion step:
with `maxCo 5; maxDiffusionCo 0.1`, 1000 iterations leave the jet at p 1.8 %, T 1.2 % and the
exterior at p 0.1 %, T 0.5 %, as the explicit march does; with `maxDiffusionCo 5` the jet leaves
it (p 4.9 % at 1000 iterations, 21.5 % at 2000, 24.6 % at 3000). That is why a case made with the data file keeps
the explicit controls. Whether the large diffusion step is unstable there or the shear layer of
the jet is moving in a march that is not time-accurate is not known yet.

The inviscid 30 kPa case with the implicit step: the jet crosses the domain in 1000 iterations
(the explicit march never brought it across), and the run then stops at iteration 2229 at an
exterior cell. Fluent's own inviscid solution is not converged either.

## Where the jet's difference comes from (2026-12-18, after 0.35.0, Linux)

Hand measurements on the viscous 30 kPa case, made with temporary switches in the solver that are
not in the product. They narrow the difference down to the turbulence variable in the far jet,
and they question the reference there.

**The flow alone holds Fluent's jet.** Continued from Fluent's solution with the implicit step
(`maxCo 5; maxDiffusionCo 5`) and the Spalart-Allmaras variable frozen at Fluent's values, the
jet stays at p 5.2 %, 5.2 %, 5.3 % from Fluent at 500, 1000 and 1500 iterations (the exterior at
0.2 to 0.3 %), and the axial speed on the axis at 2.0, 2.5, 3.0, 3.5 and 4.0 m is 2318, 2293,
1976, 1673, 1415 m/s against Fluent's 2285, 2334, 2012, 1767, 1446. With the variable solved, the
same run is 21.5 % off at 2000 iterations. So the implicit step and the large diffusion step are
not what moves the jet: the turbulence variable is.

**The turbulence equation alone does not stay at Fluent's values.** With Fluent's flow frozen and
only the Spalart-Allmaras equation marched, the variable grows without settling: in the shear
layer at 2 m its median goes from Fluent's 4.86 m²/s to 6.6, 8.6 and 10.0 at 500, 1000 and 1500
iterations, in the jet at 3 m from 7.5 to 14.0, and it spreads into exterior cells where Fluent
has the far-field value.

**Vortia's terms are the model's.** On Fluent's cells, the wall distance from the mesh agrees
with Fluent's own (`SV_WALL_DIST`, median difference 4e-8), the vorticity agrees with an
independent least-squares estimate from Fluent's velocities (within 3 % outside the thin layer at
the lip, where Vortia's limited gradient is lower), and the production and destruction terms are
the standard formula's to four digits. Fluent's case uses the standard constants, vorticity-based
production and first-order upwind for this variable, as Vortia does.

**Fluent's stored far jet does not satisfy the model's balance.** This check uses only Fluent's
data. In a steady state the flux of `rho u nuTilda` through a plane across the domain grows along
x by the production between planes (destruction is under 1 % of it away from the wall, and what
comes in through the far field carries almost none):

| Slab (m) | Growth of the flux | Production | Ratio |
|---|---|---|---|
| 1.2 to 1.4 | 0.244 | 0.229 | 1.07 |
| 1.6 to 1.8 | 0.431 | 0.401 | 1.07 |
| 2.0 to 2.2 | 0.588 | 0.615 | 0.96 |
| 2.4 to 2.6 | 0.623 | 0.813 | 0.77 |
| 2.8 to 3.0 | 0.600 | 0.982 | 0.61 |
| 3.2 to 3.4 | 0.434 | 1.033 | 0.42 |
| 3.6 to 3.8 | 0.282 | 0.974 | 0.29 |
| 4.0 to 4.2 | 0.089 | 1.026 | 0.09 |

(per 5 degree wedge, kg m²/s² per slab). From 1.2 to 2.4 m Fluent's solution balances within
7 %, which also confirms the production formula. From 2.4 m to the outlet it does not, by up to
ten times: the turbulence variable there is lower than a steady solution of the model on that
flow would have. The same check on the other two viscous cases gives 0.95, 1.03, 0.87, 0.74,
0.82, 1.04, 0.57 at 20 kPa and 0.86, 0.82, 0.73, 0.68, 0.86, 0.62, 0.34 at 40 kPa (slabs of
0.4 m from 1.2 to 4.0 m; 1.00, 0.99, 0.93, 0.75, 0.48, 0.40, 0.23 at 30 kPa).

The package's `SolutionMonitor.gz` files say why. Each viscous run ended at the iteration where
its last scaled residual, the energy's, went under Fluent's default criterion of 0.001: 0.000997
at iteration 5363 (30 kPa), 0.00100 at 6314 (20 kPa), 0.000999 at 5308 (40 kPa). The residuals
were still falling, by about half every 500 iterations. So the runs stopped on the default
criterion and not at a steady state, and the far jet had not settled. Vortia's run from its own
start agrees with Fluent up to 2 m, which is the part of the jet where the reference balances.

Tried and not kept, because they change nothing: a limit on the eddy viscosity like Fluent's
`turb-viscosity/max-limit`; the diffusion of the variable written without the squared-gradient
source; a corrected Laplacian and an unlimited gradient; a low-Mach correction of the face
velocities (the exterior moves at Mach 0.05), which made the turbulence equation diverge at
iteration 582.

One difference was found and removed: where gas comes in, Fluent's cells carry the zone's
viscosity ratio times the laminar kinematic viscosity (10.3 to 10.6 times for a ratio of 10),
and `vortia new fluent` wrote the value whose eddy viscosity is that ratio times the laminar one
(12.05 times). It now writes the ratio times the laminar viscosity. It does not change the jet.

### A steady jet of Vortia's own (2026-12-18, Linux)

To have a reference for the far jet that does satisfy the model, the viscous 30 kPa case was run
from Vortia's own start (`vortia new fluent`, no data, implicit `maxCo 5`, `maxDiffusionCo 5`)
for 12 000 iterations, about 2.2 iterations per second, and the balance above was applied to its
own cells (slabs of 0.4 m from 1.2 m; growth of the flux divided by production):

| Iteration | 1.2-1.6 | 1.6-2.0 | 2.0-2.4 | 2.4-2.8 | 2.8-3.2 | 3.2-3.6 | 3.6-4.0 |
|---|---|---|---|---|---|---|---|
| 2000 | 0.97 | 1.20 | 1.18 | 1.67 | 2.63 | 1.61 | -0.17 |
| 4000 | 1.12 | 1.30 | 1.38 | 1.17 | 1.34 | 1.64 | 1.78 |
| 6000 | 1.04 | 1.07 | 1.05 | 0.89 | 1.01 | 0.97 | 0.73 |
| 8000 | 1.03 | 1.03 | 0.99 | 0.83 | 0.93 | 0.88 | 0.44 |
| 10 000 | 1.05 | 1.06 | 1.00 | 0.86 | 0.93 | 0.84 | 0.37 |
| 12 000 | 1.08 | 1.08 | 1.01 | 0.88 | 0.94 | 0.85 | 0.36 |
| Fluent (stored) | 1.00 | 0.99 | 0.93 | 0.75 | 0.48 | 0.40 | 0.23 |

The jet's turbulence settles: from 6000 iterations on the balance holds within 15 % up to 3.6 m
(the last slab is next to the outlet, where both fall), and the pressure field changes by 0.45 %
(mean relative) between 8000 and 10 000 and 0.29 % between 10 000 and 12 000. So Vortia's own
solution is a nearly steady solution of the model where Fluent's stored one is not. It is not
Fluent's jet, though. Against Fluent's cells at 12 000 iterations: nozzle p 0.9 %, T 2.0 %;
exterior p 1.1 %, T 22 % (still drifting up, 11 %, 14 %, 17 %, 19 %, 22 % at 4000, 6000, 8000,
10 000, 12 000 iterations); jet p 9.9 %, T 13.7 %, Mach difference 0.62 on average over a mean
Mach of 2.13. The case is not declared converged: the monitor reports a global mass imbalance of
0.60 and a field change of 0.35 against tolerances of 0.001, mostly the slow exterior.

What this says about the practice: to 2 m, where Fluent's own run balances, the two agree. Past
that the stored Fluent jet is an unconverged state that stopped on the default criterion, and
Vortia's is a different, more nearly steady one, so neither cell-by-cell agreement past 2 m nor
the exterior's temperature can be asked of the comparison until Fluent's case is run on to
steady state (needs Fluent) or the exterior's slow heating is explained.

### Why the exterior heats in Vortia's own run (2026-12-19, Linux)

**Superseded on 2026-12-21**: the cause was a defect in the far-field condition, described in "The
far field that let no air in" below. The measurements here stand; the strong exterior turbulence
was a consequence of it, not the cause.

At 12 000 iterations the whole exterior of the own-start run is hot, not only the part next to
the jet: the far band (y 1.5 to 2.2 m) averages 365 to 377 K where Fluent's cells hold 300 K
exactly, and the cells against the top boundary, which takes air in at 300 K total temperature,
are at 378 K. Measured on that run (`vortia export` against Fluent's cells):

- The eddy viscosity there is about 10 m2/s (Fluent's nuTilda in the same band is 6e-4 to 0.3),
  about 2e5 times the laminar value, which is over Fluent's `turb-viscosity/max-limit` of 1e5.
- It is sustained, not left over from the start: with the turbulence model's own terms evaluated
  on Vortia's cells, production in that band is about 55 against 17 of destruction (units of
  nuTilda per second), because the exterior flow has a vorticity of 17 1/s at y 1.5 to 2.1 m
  (Fluent's cells: 0.5), 59 against 23 at y 1.0 to 1.5, 226 against 82 at y 0.6 to 1.0.
- That exterior flow is a stronger entrainment: the cells at the top boundary take in 6 to 13 m/s
  (Fluent 5), and the exterior pressure sits 1 % under the far-field value (Fluent 0.03 %).
- A cap like Fluent's `max-limit` (nut at most 1e5 times the laminar value, tried by hand on the
  state at 12 000 iterations for 1000 more) lowers the eddy viscosity from 10 to 8 m2/s and does not
  stop the heating (T 372 to 375 K in the far band).
- The exterior is still not steady: its temperature changes by 2.4 % between 10 000 and 12 000
  iterations, and the jet's shock cells move (pressure change up to 97 % in single cells, 7.5 % at
  the 99th percentile). This is why the convergence monitor, correctly, never declares the case
  converged (global mass imbalance 0.60, local 1.13, field change 0.35 against 0.001).

The far-field boundary was then tested, since it sets how much air the jet draws in. The own-start
case at 12 000 iterations was continued for 9000 more with the far field written as a static
pressure of 30 kPa (fixed value, zero-gradient velocity, 300 K for what comes in), instead of the
total-pressure condition with a characteristic speed that `vortia new fluent` writes (Fluent's zone
is a pressure inlet of 30 kPa total pressure, 300 K). Against Fluent's cells:

| Iteration | Exterior p | Exterior T | Far band nut (m2/s) | Jet Mach difference (median) |
|---|---|---|---|---|
| 12 000 (total pressure) | 1.1 % | 22 % | 10 | 0.70 |
| 15 000 | 0.2 % | 15.6 % | 6 | 0.31 |
| 17 000 | 0.2 % | 11 % | 3 | 0.34 |
| 19 000 | 0.2 % | 8.6 % | 0.2 | 0.48 |
| 21 000 | 3.9 % | 7.0 % | 5e-4 | 0.40 |

The exterior moves to Fluent's state (far band at 302 K, nuTilda at the far-field value), so the
heating comes from the entrainment the far-field condition allows. But the jet does not follow:
with the exterior's turbulence gone, the nuTilda in the jet's shear layer dies (maximum 0.14 at 1 m
and 2.2 at 2 m at 17 000 iterations, 0.00 and 0.01 at 21 000; Fluent's cells have 0.3 at 1 m), the
jet stays laminar for longer, and between 19 000 and 21 000 iterations it becomes violent (outgoing
mass 5.8 against 2.3 incoming, 1016 exterior cells over 300 m/s, pressure 3.9 % off in the exterior).
So the far jet in this case is set by how the shear layer is seeded from the exterior, and the
model's solution depends on that seed: the total-pressure far field keeps a large turbulent
exterior and a jet that is too turbulent, the static one removes it and the jet loses its
turbulence. Fluent's stored state sits between the two (nuTilda 0.4 to 0.8 m2/s in the slow
exterior, 0.3 at the shear layer's start), from a run that had not finished. Nothing here says
which of the three is the model's steady state.

## The nozzle itself: axis and exit profiles (2026-12-19, Linux)

The part of the practice that does reproduce is the nozzle. Vortia's own-start viscous run at
12 000 iterations against Fluent's cells (Mach number, pressure in kPa, temperature in K; axis
means over cells with y under 0.02 m, within 0.01 m of the station):

| x (m) | Mach Fluent | Mach Vortia | p Fluent | p Vortia | T Fluent | T Vortia |
|---|---|---|---|---|---|---|
| 0.10 | 0.25 | 0.26 | 2401.6 | 2397.8 | 2773 | 2773 |
| 0.30 | 2.16 | 2.16 | 241.2 | 247.3 | 1645 | 1646 |
| 0.50 | 2.82 | 2.79 | 79.9 | 85.8 | 1277 | 1291 |
| 0.60 | 3.10 | 3.13 | 50.1 | 49.1 | 1148 | 1136 |
| 0.70 | 3.31 | 3.36 | 35.0 | 33.3 | 1058 | 1039 |
| 0.75 | 3.40 | 3.44 | 30.4 | 29.1 | 1025 | 1007 |

Across the exit plane (x 0.745 to 0.7575 m), radius, Mach number and pressure (kPa), Fluent then
Vortia: 0.00 m 3.41, 3.45, 30.1, 28.8; 0.04 m 3.38, 3.39, 31.3, 31.9; 0.08 m 3.35, 3.34, 32.3,
34.5; 0.12 m 3.27, 3.26, 32.3, 34.6; 0.15 m (next to the wall) 3.03, 2.63, 32.2, 33.9. The
centre line is within 0.05 in Mach and 6 % in pressure at the first throat stations; the exit
differs up to 7 % in pressure and, in the wall's boundary layer, 0.4 in Mach.

## The 20 and 40 kPa cases from Vortia's own start (2026-12-19, Linux)

`vortia new fluent` on FFF-5 (20 kPa) and FFF-6 (40 kPa) without data, implicit maxCo 5 and
maxDiffusionCo 5, 12 000 iterations (~2 it/s), compared with Fluent's cells:

| case | iteration | nozzle p / T | exterior p / T | jet p / T | jet Mach diff (median) |
|---|---|---|---|---|---|
| 40 kPa | 2000 | 0.9 / 2.0 % | 2.1 / 11.9 % | 13.1 / 32.1 % | 0.94 |
| 40 kPa | 8000 | 0.9 / 2.0 % | 1.0 / 20.1 % | 9.3 / 19.1 % | 0.77 |
| 40 kPa | 12 000 | 0.9 / 2.0 % | 1.1 / 26.5 % | 9.2 / 17.1 % | 0.76 |
| 20 kPa | 2000 | 0.7 / 1.1 % | 2.1 / 10.1 % | 19.6 / 28.9 % | 1.24 |
| 20 kPa | 8000 | 0.7 / 1.1 % | 0.4 / 4.2 % | 8.8 / 8.7 % | 0.32 |
| 20 kPa | 12 000 | 0.7 / 1.1 % | 0.3 / 3.1 % | 7.6 / 5.5 % | 0.16 |

- The nozzle agrees as in the 30 kPa case. The 40 kPa case repeats the 30 kPa exterior heating
  (T 26 %, still rising); the 20 kPa case does not (T 3 %) and its jet is the closest of the three.
- The 20 kPa case diverged at iteration 190 with maxCo 5 ("smoothSolver ... Final residual = NaN"
  in the nuTilda/energy solves, the known linear-solve fragility); with maxCo 2 it ran through.
- Neither case meets the convergence monitor at 12 000 (status `limit`; 20 kPa global mass 0.09,
  field change 0.79; 40 kPa global mass 0.66, field change 0.09).

## The far field that let no air in (2026-12-21, Vortia 0.36.1, Linux)

The own-start runs above heated because of a defect in `farFieldCharacteristicVelocity`, the
velocity condition `vortia new fluent` wrote on the far field since 0.34.1. Where air should come
in it took the outgoing Riemann invariant, `u + 2c/(gamma - 1)`, with the speed of sound of the
cell inside, and matched it to the total temperature outside. That is right only when both sides
share their entropy. Beside a cell a few degrees warmer than the reservoir the match has no inflow
solution, so the face was shut: with 300 K outside and the cell moving in at 10 m/s, the face got
9.9 m/s beside a 300 K cell, 5.9 beside 301 K and nothing beside 305 K. Once the exterior was
warm, no fresh air came in to cool it. Applying the formula to the stored cells beside the 275
far-field faces:

| Own-start run, old condition | Faces whose cell moves inward | Of those, shut | Exterior T from Fluent |
|---|---|---|---|
| 40 kPa, 12 000 iterations | 256 | 256 | 26.5 % |
| 30 kPa, 12 000 iterations | 257 | 256 | 22 % |
| 20 kPa, 12 000 iterations | 268 | 165 | 3.1 % |

`farFieldPressureVelocity` replaces it: the air comes in at the speed `q` at which the pressure of
the reservoir's gas, `p0 (1 - q^2 / (2 cp T0))^(gamma/(gamma-1))`, meets the pressure the wave from
the cell carries, `p + rho c (u_n + q)`. The cell's temperature enters only through its impedance
`rho c`. The unit test `the_far_field_lets_cold_gas_in_beside_a_hot_cell` checks that a steady
10 m/s inflow is kept beside cells from 250 to 1500 K, and that the old condition gives zero at
305 K. A case that names the old condition still runs with it; make the case again to get the new
one.

The three viscous cases made again and run from Vortia's own start (implicit, `maxCo 5`,
`maxDiffusionCo 5`), against Fluent's cells:

| Case, iteration | Exterior p | Exterior T | T at y 1.5 to 2.2 m (Fluent) | Jet p | Jet Mach difference (median) |
|---|---|---|---|---|---|
| 30 kPa, 2000 | 1.2 % | 8.4 % | 311.6 K (300.0) | 14.9 % | 0.64 |
| 30 kPa, 4000 | 1.6 % | 7.3 % | 306.1 K | 17.4 % | 0.49 |
| 40 kPa, 2000 | 1.5 % | 8.6 % | 311.6 K (300.5) | 17.2 % | 0.62 |
| 40 kPa, 4000 | 1.1 % | 5.1 % | 304.4 K | 16.6 % | 0.45 |
| 20 kPa, 2000 | 2.0 % | 7.0 % | 310.1 K (304.9) | 21.6 % | 1.20 |
| 20 kPa, 4000 | 2.3 % | 7.4 % | 305.2 K | 21.9 % | 0.78 |

- The far band cools towards the air outside instead of heating (it was at 365 to 380 K), and its
  eddy viscosity is about 1e-3 m2/s instead of 10.
- The 20 kPa case no longer diverges at iteration 190 with `maxCo 5`.
- The jet is not reproduced: its pressure is still 17 to 22 % off and the runs are still changing.
- The far-jet comparisons in the sections above were made with the shut far field and have to be
  read with that in mind.

## The corrected far field at 12 000 iterations (2026-12-22, Vortia 0.36.2, Linux)

The three runs of the section above, taken on by hand to 12 000 iterations, against Fluent's cells:

| Case | Nozzle p / T | Exterior p / T | T at y 1.5 to 2.2 m (Fluent) | Jet p | Jet Mach difference (median) | Global mass imbalance |
|---|---|---|---|---|---|---|
| 20 kPa | 0.9 / 2.0 % | 3.1 / 6.7 % | 305.2 K (304.9) | 28.5 % | 0.38 | 0.55 |
| 30 kPa | 0.9 / 2.0 % | 2.2 / 7.2 % | 304.6 K (300.0) | 27.1 % | 0.34 | 0.63 |
| 40 kPa | 0.9 / 2.0 % | 2.8 / 7.5 % | 306.8 K (300.5) | 20.3 % | 0.31 | 0.76 |

The heating is gone at the three pressures, and it does not come back. **The jet is not
reproduced and does not settle**: at 40 kPa its pressure changes by 20 to 130 % between 10 000 and
12 000 iterations from 1.2 to 3.2 m. Its pressure is no closer to Fluent's than at 4000 (17 to
22 % off then). The convergence monitor ends the runs at the iteration limit.

**The jet is still pushing out its start-up.** On the axis the fast core ends in a slow, very
turbulent stretch (nuTilda over 20 m2/s, Fluent's jet under 9) that fills the rest of the domain.
The point where it begins moves downstream in the three runs, more and more slowly:

| Where nuTilda passes 1 m2/s on the axis | 1000 it | 4000 | 8000 | 10 000 | 12 000 |
|---|---|---|---|---|---|
| 20 kPa | 1.37 m | 1.68 | 2.13 | 2.24 | 2.38 |
| 30 kPa | 1.37 m | 2.00 | 2.19 | 2.27 | 2.53 |
| 40 kPa | 1.54 m | 1.96 | 2.18 | 2.34 | 2.64 |

The domain ends near 4.3 m. The 40 kPa run was taken further: the stretch stops near 2.9 m (see
"The start does not explain the jet").

**A stop on the way, and its cause.** With 0.36.1 the 30 kPa run stopped at iteration 10 404 and
the 20 kPa one at 10 579 with `singular matrix: symGaussSeidel: a zero diagonal` in the nuTilda
equation. What comes in through the far field carries a fixed nuTilda, and the condition decided
which faces those are by the velocity at the end of the step, while the equation carries the mass
flux of its start. On a face whose flow turned round in between (4 to 15 of them in a typical step
of the 20 kPa run) the value was held as if the air came in while the flux left. That takes the
flux off the cell's diagonal: a corner cell with two such faces was measured at -0.009. The
condition now follows the flux of the equation (0.36.2). Started again from the same state at 8000,
both runs reach 12 000 without a failed solve. The 40 kPa run did not stop, and its row is from
0.36.1.

**What the jet lacks.** The boundary layer that leaves the nozzle is laminar in both codes (nuTilda
under five times the laminar viscosity along most of the wall in Fluent, up to 14 times in Vortia).
Fluent's jet becomes turbulent at the lip because the air it draws in there is turbulent already:
nuTilda 0.15 m2/s at 40 kPa and 0.27 at 30 kPa beside the lip, against 0.003 in Vortia, where the
jet's edge stays nearly laminar to about 2 m. Fluent did not start from that air: its case file
says hybrid initialisation with a viscosity ratio of 10, so the turbulence grew during the run and
stayed in the recirculating air.

To test it, the 40 kPa state at 12 000 was continued twice for 2000 iterations: as it was, and
with Fluent's nuTilda put in the slow air beside the jet where it was larger (9432 cells, y 0.1 to
1.4 m).

| 40 kPa at 14 000 | Exterior p | Jet p | Change of jet p in the last 1000 iterations, 1.2 to 3.2 m | Global mass imbalance |
|---|---|---|---|---|
| Continued as it was | 0.7 % | 12.3 % | 6 to 42 % | 0.14 |
| With Fluent's nuTilda in the slow air | 0.1 % | 8.3 % | 1 to 5 % | 0.05 |

With the turbulent air the jet was steadier and closer to Fluent at 14 000, but that did not last:
see the next section.

## The start does not explain the jet (2026-12-22, Vortia 0.36.3, Linux)

The two 40 kPa runs of the section above were taken to 18 000 iterations, and a third one was
started from Fluent's own solution with the corrected far field and the implicit step:

| Jet p against Fluent, 40 kPa | | | | |
|---|---|---|---|---|
| Own start, continued as it was | 14 000 it: 12.3 % | 15 000: 12.0 % | 16 000: 15.4 % | 18 000: 17.3 % |
| Own start, Fluent's nuTilda put in the slow air at 12 000 | 14 000 it: 8.3 % | 15 000: 10.5 % | 16 000: 15.6 % | 18 000: 14.4 % |
| From Fluent's solution | 1000 it: 3.5 % | 2000: 7.6 % | 3000: 13.4 % | 4000: 17.1 % |

- **All three end 14 to 17 % off, Fluent's own solution included.** The difference is in what
  Vortia computes, not in where it starts. Fluent's stored solution is not a steady one past 2.4 m
  (see above), so part of the 17 % may be Fluent's; how much is not known.
- **The slow stretch does not leave the domain** in the two runs from Vortia's start. The point
  where it begins (nuTilda over 10 m2/s on the axis) stops: 2.86 m at 14 000, 2.90 at 16 000 and
  2.93 at 18 000. The run from Fluent's solution has no such stretch at 3000.
- **What differs first is the air outside.** In Fluent the air beside the jet goes back towards the
  nozzle at about 15 m/s and carries the jet's turbulence with it (nuTilda 0.3 to 1 m2/s there).
  In Vortia that return flow is missing: the mean speed at y 0.3 to 1 m stays between 5 m/s back
  and 8 m/s forward, clean air from the far field takes its place, and nuTilda falls under
  0.1 m2/s within 1000 iterations from Fluent's solution. Why is looked at in the next section.

**The edge of the domain swung for ever.** Found on the way: with the implicit step, the cells at
the far field never settled. Beside the corner over the nozzle their pressure was scattered by up
to 2000 Pa (Fluent: 40 000 Pa in all of them) and a false stream of about 17 m/s ran along the
edge. The sweep gave an open face half of the wave it answers with. With the whole of it (0.36.3)
the scatter is under 20 Pa after 500 iterations and the stream falls to 2 m/s after 1000. The change is only in
how the step is solved, not in the equations. **It does not bring the jet closer**: 17.5 % at
18 000 with the edge corrected since 17 000, and 3.6 % at 1000 from Fluent's solution.

A start without the turbulence model was tried too: the jet crosses to 3.2 m in 1000 iterations,
but the air outside is left far from Fluent's (exterior p 12 % off at 2000), and with the model
switched on at 1000 the jet is 26 % off at 2000. It is not kept.

## The lip and the return flow (2026-12-22, Vortia 0.37.0, Linux)

Same case: 40 kPa, from Fluent's solution, implicit step.

**The jet's edge thickened at the lip.** The mesh has cells of 10 to 20 mm there, for an edge that
in Fluent is 5 mm wide. The central flux (`Kurganov`) spreads a slip line at the speed of sound:

| At x = 0.8 m, 100 iterations | Fluent | `Kurganov` | `HLLC` |
|---|---|---|---|
| Width of the edge (20 to 80 % of the axis speed) | 5 mm | 22 mm | 5 mm |
| Lowest and highest pressure beside the jet, x 1.2 to 1.4 m | -298 and 1083 Pa | -1709 and 8565 Pa | -1386 and 2023 Pa |

`fluxScheme HLLC;` in `system/fvSchemes` is new in 0.37.0, for `vortiaCentralFoam` only. It adds the
wave between the two sound waves, so a slip line at rest passes nothing. With it the edge keeps
Fluent's width and the pressure pockets of thousands of Pa that rolled downstream do not form.

**It is not the default, because the jet as a whole does not get closer.** At 1200 iterations the
jet p is 3.2 % off (`Kurganov`: 3.6 % at 1000, 4.6 % at 1500), but at 2200 it is 7.4 % (7.6 % at
2000), and the jet's temperature is 9.2 % off. The edge ends too sharp: the outside air has lost its
turbulence and nothing thickens the edge any more, which the false spreading of `Kurganov` hid.

From Vortia's own start it runs, with no clear gain. After 2000 iterations at 40 kPa the jet p is 11.3 %
off (`Kurganov` 17.2 %) and its T 31.6 % (30.9 %); at 20 kPa p 26.1 % (21.6 %) and T 33.8 % (29.3 %).
At 20 kPa its log has 33 lines about rejected steps, all recovered, and `Kurganov`'s none. The jet is
still crossing the domain in all four runs.

**Fluent's return flow is not in balance.** The forces on a box of the outside air
(x 0.8 to 2 m, y 0.5 to 1.2 m) were added up from Fluent's stored cells, per radian:

| Fluent's solution | Momentum of the air in the box | Net force on it | Time in which that force stops it |
|---|---|---|---|
| 40 kPa | -3.5 kg m/s | +62 N | 0.06 s |
| 30 kPa | -3.0 kg m/s | +75 N | 0.04 s |
| 20 kPa | -1.0 kg m/s | +7 N | 0.15 s |

In a finished solution the net force is zero. At 30 and 40 kPa it brakes the return flow, and it does
so in the six boxes tried (at 40 kPa also with three spacings of the derivatives); the mass of the 40 kPa box closes
to about 1 %. So the stored return flow was still dying out when Fluent stopped (its own criterion, energy
residual under 1e-3), and Vortia losing it is what those forces ask for. With the far jet, which does
not balance either, **the air outside at 30 and 40 kPa is not a reference to match cell by cell**.
This is a balance worked out from the stored cells; Fluent was not run further to confirm it.

Tried and not kept: a correction of the velocity jump at low speed (Thornber). No effect at 500
iterations.

## The jet against a published test (2026-12-22, Vortia 0.39.0, Linux)

The practice's stored solutions stop before the far jet settles, so they cannot say whether
Vortia's jet is right. A measured jet can: Eggers' of 1966, cold air at Mach 2.22 into still air
at the same pressure. The case, the scripts, the sources and every run are in
[`benchmarks/supersonic-jet-eggers`](../benchmarks/supersonic-jet-eggers/README.md).

| Speed on the axis over the exit's | 26.9 radii | 43.9 | 52.0 | 61.6 |
|---|---|---|---|---|
| Measured | 0.941 | 0.664 | 0.557 | 0.453 |
| k-omega SST with `SuzenHoffmann` | 0.965 | 0.643 | 0.522 | 0.421 |
| k-omega SST | 0.718 | 0.444 | 0.376 | 0.319 |
| Spalart-Allmaras, the practice's model | 0.724 | 0.431 | 0.356 | 0.293 |

- **With the practice's model Vortia slows the jet much too early.** The literature says the same of
  the model: for round jets
  [NASA TM 110446](https://ntrs.nasa.gov/api/citations/19970017828/downloads/19970017828.pdf) gives a
  spreading rate of 0.253 against 0.086 to 0.095 measured. This does not explain the difference with
  Fluent, which uses the same model.
- **`vortiaCentralFoam` now takes `kOmegaSST`**, checked against the exact decay of turbulence in a
  uniform stream (error 2.2 % with 50 cells, 1.2 % with 100).
- **`kOmegaSSTCoeffs { compressibilityEffects SuzenHoffmann; }`** adds what compressing the eddies
  takes from a fast jet's turbulence. It is off by default, as in Fluent, and it is meant for free
  jets. `Wilcox`, the form in Fluent's theory guide, acts less at this Mach number.

## The implicit step settled on a wrong flow (2026-12-22, fixed in 0.39.0, Linux)

Looking for why no run is ever declared converged, two causes were found.

**Viscosity was applied outside the implicit sweep.** The sweep took the convective fluxes alone, and
friction and conduction were added after it. A run then stopped where the two parts cancelled, not where
the fluxes balance, and that place depended on the time step. In a small mixing layer of two
supersonic streams, at Courant 5, the settled speeds were off by 23 % of the difference between the
streams and the cells left 2.5 % of the mass unbalanced. The sweep now takes all the fluxes, and
the equations after it solve only for how the viscous terms change. The same layer then settles on the
same flow at Courant 0.2 (explicit), 1 and 5, to 5e-13, with the mass closed to 1e-14
(`rust/vortia-solvers/tests/rho_central_viscous_step.rs`).

**This touches every viscous result with `implicit yes` on this page before this section**
(0.35.0 to 0.38.0): the jets from Vortia's own start, those continued from Fluent's solution
with the large diffusion step, and the comparisons of `HLLC`. They are kept as the record of what was
run, not as Vortia's answer. The explicit runs and the inviscid ones are not affected.

**At `maxCo 5` the core of a jet swings for ever**, as Eggers' jet shows; at 2 it settles.
`vortia new fluent` now writes `maxCo 2`.

What it changes in the practice, 40 kPa, from Fluent's solution at `maxCo 2; maxDiffusionCo 5`:

| Against Fluent | Nozzle p, T | Exterior p, T | Jet p, T |
|---|---|---|---|
| 500 iterations | 0.7 %, 1.1 % | 1.7 %, 1.9 % | 7.1 %, 6.2 % |
| 1000 | 0.7 %, 1.1 % | 1.3 %, 4.5 % | 5.9 %, 9.5 % |
| 2000 | 0.7 %, 1.1 % | 0.7 %, 6.5 % | 8.5 %, 9.6 % |

The nozzle is a little closer to Fluent. **The jet still leaves Fluent's solution**, so the wrong step was
not the reason for that difference.

No run of the practice meets the convergence criterion yet: the slow outside air keeps moving by a few per
cent of its own speed, and the slope limiters keep the last digits of the core moving. The section on
`freezeLimiters` below deals with the second.

## k-omega SST for a Fluent case (2026-12-22, Vortia 0.39.0, Linux)

`vortia new fluent DIR X.cas.h5 turbulence=kOmegaSST` writes the case with k-omega SST, whatever
Spalart-Allmaras the Fluent case had; `turbulence=kOmegaSST-SuzenHoffmann` adds the correction for
fast jets. The turbulence that comes in has the intensity and the viscosity ratio of the
Fluent zones. A Fluent case that already uses a two-equation model needs the option too: its file says that
it is a k-omega model but not reliably which, so the person names it. Fluent's saved solution is
not read for this model yet. The 40 kPa case is made this way and runs; it has not been taken across the
domain, so there is no comparison yet.

## A run that can close its balance: `freezeLimiters` (2026-12-22, Vortia 0.39.0, Linux)

`freezeLimiters N;` in `controlDict`, with `implicit yes`, lets the slope limiters close but not open again
after iteration `N`. What it does and what it costs is in [`SUPERSONIC_NOZZLE.md`](SUPERSONIC_NOZZLE.md).

- **Eggers' jet on the half mesh, k-omega SST with `SuzenHoffmann`, is declared converged**, the first
  jet that is: 15 800 iterations after continuing a run without the option, with a local mass imbalance
  near 1e-6. The speeds on the axis did not change in the third decimal. The last tolerance to be met was the
  change of the fields, by the slow outside air. It takes unlimited gradients too: `gradSchemes { default Gauss linear; }`. With
  `cellLimited` the velocity gradient of the viscous terms keeps the balance from closing.
- **Spalart-Allmaras diverges with an unlimited gradient of `nuTilda`.** With
  `grad(nuTilda) cellLimited Gauss linear 1;` beside the default above it runs. After 28 800 more iterations the
  mass and the fields met their tolerances; the equations were at 1.7e-5 against 1e-5 when it was stopped. That
  run used an earlier form of the option, which kept the limiters exactly as they were, and was not repeated.
- **The full mesh is not declared converged, but it closes** (2026-12-23, with the correction below). After 22 000
  iterations the mass and the equations meet their tolerances (2e-5 and 3e-7) and the change of the fields, by
  the slow outside air, stays at 0.006 to 0.017 against 0.001. The axis keeps the published values; the far half
  radius does not, and [the benchmark](../benchmarks/supersonic-jet-eggers/README.md) is corrected.
- The practice's own case is below: it does not converge.

## The 40 kPa case with the corrected step (2026-12-22, Vortia 0.39.0, Linux, by hand)

Volume-weighted mean difference from Fluent's solved case, same cells, Spalart-Allmaras:

| Run | Iterations | Nozzle p | Exterior p / T | Jet p / T |
|---|---|---|---|---|
| Vortia's own start | 5000 | | | 19.1 % / |
| | 9000 | | | 17.6 % / |
| | 12 000 | 0.7 % | 2.2 % / 6.6 % | 19.7 % / 22.7 % |
| From Fluent's solution, no option | 3000 | 0.7 % | 0.3 % / | 7.2 % / 7.4 % |
| The same, continued with `freezeLimiters` and unlimited velocity gradients | 5000 | | | 5.7 % / |
| | 7000 | | | 4.7 % / |
| | 9000 | 0.7 % | 0.3 % / 5.2 % | 4.7 % / 5.6 % |

- **From Fluent's solution the jet no longer leaves it.** Before the correction it was 17 % off at 4000 iterations
  and growing. On the axis the speed is within 5 % of Fluent's up to 2.8 m, and too low beyond (1183 m/s against
  1623 at 3.6 m), where Fluent's stored solution is not a steady reference.
- **It is not converged.** At 9400 iterations the mass imbalance of the worst cells is 1.5 and the change of the
  fields 0.99, against tolerances of 0.001. `freezeLimiters` alone does not settle this case.
- **From its own start the jet does not cross the domain.** Its head advances some 0.4 m per 1000
  iterations and stalls near 2.4 m; the axis speed at 3.2 m is a third of Fluent's.
- **k-omega SST with `SuzenHoffmann` from its own start is worse:** 41.8 % at 7000 iterations, and the run
  stopped with an error at 7996 in a cell of the far field's top corner.

### One cell held the whole domain still

At about iteration 7500 the run from Fluent's solution began to reject updates, 314 in all. Each rejection halved
the local step of every cell, and a step recovers by 10 % per iteration at most, so one bad cell all but stopped
the calculation. The change of the fields then falls although nothing has settled; a large `equationError` beside a
small `fieldChange` gives it away. Now the step is halved in the cells at fault and smoothed around them, and in
every cell only after 15 attempts. The log says how many cells and where the first one is.

The run from iteration 7000 was repeated with this change and went on to 9800, but that does not show the change
at work: it had no rejection at all. A restart forgot the values the limiters were held at, and left them free
for another `N` iterations (corrected in 0.39.1, below), and that alone was enough to miss the failure. What shows it is the automated test, and an artificial start with the jet laid
out to the outlet: it froze from about iteration 1000 before the change and goes on after it.

There the cell at fault was always the same one, at the outlet beside the jet: it emptied to a vacuum. The next
section has the cause and the correction.

## The practice from Vortia's own start (2026-12-22, Vortia 0.39.0, Linux, by hand)

Three things kept a case with no Fluent data from getting its jet across the domain. Each has an automated test
that fails without its correction.

### An outlet that emptied cells

The outlet used the pressure outside and the cell's own velocity. A subsonic cell that had fallen below that
pressure was then asked for gas as dense as the gas outside, up to ten times what it held, and the emptier it was
the worse. Now the outlet's velocity comes from the wave between the cell's pressure and the one outside, so such a
cell fills again; and a supersonic flow keeps its own pressure only while a normal shock at its Mach number would
reach the pressure outside (`shockAwareOutletVelocity`, `shockAwarePressureOutlet`). Cases made before keep the
conditions they were written with: make them again to get these.

### A jet that had to cross the domain cell by cell

`vortia new fluent` without data now starts with the jet laid out from the lip to the outlet: gas expanded to the
pressure outside, on the line that leaves the lip. A nozzle whose walls reach the outlet, one that does not choke,
and one with a shock inside keep the start they had. The case also holds its limiters from iteration 3000 and
does not limit the velocity gradients.

### A viscous step that pushed the wrong way on slanted cells

At 40 kPa a quiet cell of the exterior, far from the jet, cooled to nearly 0 K about iteration 5600; at 30 and
20 kPa the same happened at 2800 and 950. On a mesh whose cells are not square to their faces the viscous force has
a second part, the correction for that slant. The implicit step already takes it into account over the whole step,
but the momentum and energy equations that follow added it again from the new velocity, explicitly. With
`maxDiffusionCo 5` the sum had the wrong sign and grew by about 1.4 % per iteration. In the test, a 1.4 m/s bump
in still gas reached 363 m/s; now it dies out with steps of 0.5, 5 and 50. It was found before 0.39.0
was published; whether earlier versions had it was not checked. The converged Eggers jet on the half mesh does not change: 2000 iterations more leave its axis
speed the same to three decimals.

### What it gives

Volume-weighted mean difference from Fluent's solved cases, same cells, Spalart-Allmaras, no step rejected:

| Exterior pressure | Iterations | Nozzle p / T | Exterior p / T | Jet p / T | Jet p before, 12 000 iterations |
|---|---|---|---|---|---|
| 40 kPa | 3000 | 0.7 % / 1.1 % | 0.4 % / 7.0 % | 6.2 % / 11.7 % | |
| | 4000 | 0.7 % / 1.1 % | 0.3 % / 5.5 % | 7.1 % / 8.7 % | 19.7 % |
| 30 kPa | 3000 | 0.7 % / 1.1 % | 0.9 % / 8.2 % | 12.3 % / 9.1 % | |
| | 4000 | 0.7 % / 1.1 % | 0.4 % / 6.7 % | 6.5 % / 6.1 % | 27.1 % |
| 20 kPa | 3000 | 0.7 % / 1.1 % | 2.7 % / 10.9 % | 16.7 % / 8.7 % | |
| | 4000 | 0.7 % / 1.1 % | 1.2 % / 6.3 % | 12.1 % / 6.7 % | 28.5 % |

The last column is the own start of 0.36.2 at 20 and 30 kPa, and at 40 kPa the one of 0.39.0 before these three
corrections.

- **The jet now crosses the domain** at the three pressures, in a third of the iterations that used to leave it
  half way. At 30 kPa the speed on the axis is within 3 % of Fluent's up to 2.8 m, and 5 to 13 % low beyond.
- **At 40 kPa it goes on closing in.** Another run, which had taken its first 5400 iterations with the old viscous
  step, was at 9400 within 0.1 % and 4.1 % in the exterior and 5.0 % and 4.2 % in the jet, with the axis at
  Fluent's speed up to 2.4 m, 5 % over at 2.8, 3 % under at 3.2 and 14 to 28 % under beyond.
- **None is converged, and none is declared so.** In that run, between 7400 and 8400 iterations, the pressure on
  the axis from two metres on still moved by 1.5 to 3.6 kPa on average, while the jet's first half metre
  past the lip moved by 3 to 30 Pa and the air more than half a metre from the axis by 6 to 150 Pa.
- Beyond 2.4 m Fluent's stored solutions are not a steady reference, so part of the far difference is theirs.

## The practice with the axis free (2026-12-23, Vortia 0.39.1, Linux, by hand)

The runs above had two more things against them. Each has an automated test that fails without its correction.

### The axis marched some 150 times slower than the rest

A wedge's two side faces are tenths of a millimetre apart beside the axis. `maxDiffusionCo` counted them as if
heat and momentum had to cross them, so where the turbulent viscosity is high the cells on the axis took
steps 150 to 300 times shorter than their neighbours. A slow core of turbulent gas that had formed there at the start
stayed: that is the axis that kept moving from two metres on, and the low speed beyond. Nothing crosses the sides of
a wedge except the hoop stress, which the implicit step already solves for, so with `implicit yes` they no longer
count. The explicit step is as it was. In the test the ratio between the steps away from the axis and by it falls
from 175 to 1.1.

### A run that was continued let go of its limiters

`freezeLimiters N` counted from the last time the run was continued, not from the start of the case. Stopping and
continuing gave the limiters another `N` free iterations and lost the balance that had been reached. It now counts the
iterations of the case.

That was not enough here. A run that forgot how far each limiter had closed began to settle again: the 40 kPa case,
continued from 9500 with only the count corrected, went in 500 iterations from a local mass imbalance of 0.08 to 0.83, and the
jet from 4.7 to 5.8 % off in pressure. The held limiters are now saved with each written time, in
`TIME/uniform/heldLimiters`, and a run that goes on starts from them. In the test, stopping and going on differs from not
stopping by 6e-9 of the speed; without the file, by 2.5e-3.

### What it gives

From Vortia's own start, no step rejected. Volume-weighted mean difference from Fluent's solved cases:

| Exterior pressure | Iterations | Nozzle p / T | Exterior p / T | Jet p / T | Jet p / T before, 4000 iterations |
|---|---|---|---|---|---|
| 40 kPa | 4000 | 0.7 % / 1.1 % | 0.2 % / 5.3 % | 9.1 % / 8.5 % | 7.1 % / 8.7 % |
| | 7000 | 0.7 % / 1.1 % | 0.1 % / 3.9 % | 4.7 % / 4.2 % | |
| | 9500 | 0.7 % / 1.1 % | 0.1 % / 4.3 % | 4.7 % / 4.6 % | |
| 30 kPa | 4000 | 0.7 % / 1.1 % | 0.4 % / 6.6 % | 5.4 % / 5.0 % | 6.5 % / 6.1 % |
| | 7000 | 0.7 % / 1.1 % | 0.1 % / 6.6 % | 5.8 % / 3.6 % | |
| | 9000 | 0.7 % / 1.1 % | 0.1 % / 6.8 % | 6.2 % / 3.9 % | |
| 20 kPa | 4000 | 0.7 % / 1.1 % | 1.3 % / 6.3 % | 16.2 % / 5.2 % | 12.1 % / 6.7 % |
| | 7000 | 0.7 % / 1.1 % | 0.2 % / 3.3 % | 7.9 % / 2.7 % | |
| | 9000 | 0.7 % / 1.1 % | 0.2 % / 2.5 % | 5.7 % / 2.4 % | |

The 40 kPa run did not stop from the start to 9500. Those at 20 and 30 kPa stopped with the machine that ran them and
went on from 3000, the iteration at which the limiters begin to be held, so nothing was lost. They used builds with the first
correction only, or with the first and the count: the rest changes nothing in a run that is not continued.

At 4000 iterations the runs are no closer than before, and at 20 kPa farther. The gain is that they now go on closing in.

Speed on the axis at 40 kPa, m/s:

| x, m | 0.8 | 1.2 | 1.6 | 2.0 | 2.4 | 2.8 | 3.2 | 3.6 | 4.0 |
|---|---|---|---|---|---|---|---|---|---|
| Fluent | 2327 | 2411 | 2161 | 2333 | 2144 | 2113 | 1906 | 1623 | 1389 |
| Vortia, 9500 iterations | 2345 | 2442 | 2166 | 2334 | 2137 | 2220 | 2309 | 2075 | 1840 |

- **At 40 kPa the jet has settled, though the solver does not say so.** From 7000 to 9500 iterations its difference
  from Fluent stays at 4.6 to 4.7 % in pressure. Between 9000 and 9500 its speed moves by less than 9 m/s in 2200 and its
  pressure by less than 0.5 kPa in 40, averaged over any part of the jet. What keeps the criterion from being met is the
  slow air outside, a few m/s that change by a tenth of their value, and small eddies in the edge of the jet.
- **The shock cells on the axis fall where Fluent has them** up to 2.4 m, with the speed within 1.3 %.
- **Beyond that Vortia's jet is now too fast**, 5 % at 2.8 m and 21 to 32 % from 3.2 m on. Its edge carries less
  turbulence than Fluent's near the lip and opens later. Fluent's stored solution is not steady there, so how much of this is
  Vortia's is not known.
- **At 30 kPa it is much the same:** within 5 % up to 2.8 m, 17 to 39 % too fast beyond, and the difference in the jet
  has stayed near 6 % since 6000.
- **At 20 kPa the whole axis agrees:** at 9000 iterations the speed is within 3 % of Fluent's from the exit to 4 m. At 7000
  the jet was still on its way there, 34 % slow at 4 m.
- **None is converged, and none is declared so.**

## The walls of a Fluent case (2026-12-23, Linux)

`vortia new fluent` made every wall still, smooth and adiabatic without looking at what the Fluent case said. The
practice's six cases have that wall, so their results stand, but another case could be solved wrongly in silence.

- A viscous case whose wall moves, is rough or is not no-slip is refused, with the wall's name and the reason.
- A wall that exchanges heat is refused too, unless the person says what it does:
  `wall-temperature=K` holds every wall at that temperature and `wall-temperature=adiabatic` leaves the heat out. Fluent's
  file names each thermal condition by a number (`thermal-bc`) that its manuals do not list. Only the one of a new wall, a
  heat flux of zero, is known from the practice's files, so the others are not guessed.
- An inviscid gas does not conduct heat and feels no wall: nothing is checked there.

Walls held at a temperature are checked against an exact solution, gas dragged along a ring between two of them: the
temperature is 3.4 % of its rise off with 20 cells across (`rho_central_viscous_step.rs`) and 0.5 % with 40 (by hand); the speed,
0.05 %. That is laminar. The heat through a turbulent wall with wall functions has not been compared with anything.

## The report, and what it uncovered (2026-12-23, Linux, by hand)

`vortia nozzle CASE [FOLDER]` writes what the practice asks for from a solved case: the profiles across the exit and along the
axis, the maps, the mass flow, the thrust and the one-dimensional theory for the same walls. `reference=CHART.csv` adds a chart
exported from CFD-Post, drawn over Vortia's and with the difference in numbers. It reads what each file says it holds:
the practice's "velocidad" chart at 30 kPa holds pressure, and is compared as pressure. The point on the wall is left out, because Vortia's
last value is that of the last cell.

### Vortia's exit was 10 % low on the axis

Set against the practice's nine viscous charts, the results of the section above gave: pressure 3.4 to 4.1 % off on average and 10 % on the
axis, temperature 1.9 % and 3.1 %, speed 0.6 % and 0.9 %. The mean over the nozzle's cells, 0.7 %, had hidden it.

The cause is the order of the scheme. The throat is a corner, and sends a wave to the axis that crosses the
nozzle to the exit. With slopes limited in the cells (second order) Vortia keeps it sharp; in Fluent's solution it is spread over
several cells, as a first-order scheme does. The same 30 kPa case at first order, continued from
Vortia's solution, against the same file:

| 30 kPa, viscous | Fluent's cells | Vortia, second order | First order, Kurganov flux | First order, HLLC flux |
|---|---|---|---|---|
| Iterations | converged at 5363 | 9000 | 9000 + 1000 | 9000 + 2000 |
| Nozzle, 4588 cells: p / T / Mach | | 0.7 % / 1.1 % / — | 0.4 % / 0.7 % / 0.018 | **0.2 % / 0.2 % / 0.005** |
| Exit pressure against the chart: mean / worst | 1.4 % / 1.9 % | 4.1 % / 10.2 % | 0.3 % / 1.1 % | 1.0 % / 1.7 % |
| Exit temperature against the chart: mean / worst | 0.4 % / 0.7 % | 1.9 % / 3.1 % | 0.8 % / 1.3 % | 0.2 % / 0.4 % |
| Mass flow, kg/s (theory 15.86) | 15.140 | 15.250 | 14.934 | **15.140** |
| Thrust against 30 kPa, N | 34 320 | 34 705 | 33 815 | **34 344** |

- Fluent's own cells are 1.4 % from its own chart, because CFD-Post interpolates to a line. Below that a difference says nothing.
- **At first order with HLLC, Vortia's nozzle is Fluent's:** the same mass flow to four figures and the thrust within 0.1 %.
- The mass flow is 4.5 % under the one-dimensional theory in both programs, so in this nozzle it is not
  an error of Vortia's. The corner at the throat is the likely reason; it has not been isolated, nor other nozzles checked.
- **The practice's files do not say in words which order was used.** The Workbench script that prepares the drawn nozzle picks the first
  entry of the *Flow* list of *Solution Methods*, which agrees with first order without naming it. The solved cases hold `(amg-c/scheme 0)`, which Fluent's manuals do not
  explain. That the solution is of first order is deduced from the agreement. In Fluent it is under *Solution → Methods → Spatial
  Discretization → Flow*.
- First order is not more right. It is what repeats this practice. Which of the two is nearer the true flow has not been measured here,
  with a finer mesh for instance; in general the second order is.

`vortia new fluent ... order=first` writes the case that way: `upwind` reconstruction, HLLC flux and no limiters to hold. The default
is still `order=second`.

From the command's own start the nozzle gets there at once: at 1000 iterations it is 0.2 % from Fluent in pressure and temperature
and 0.005 in Mach, and at 2000 its mass flow is 15.140 kg/s. The jet had not crossed the domain by then (13.9 % off in pressure), so nothing
is said here about the far jet at first order.

## The drawn nozzle of 3.81 MPa (2026-12-23, Linux, by hand)

The practice's drawing is a cone of 10° for 3.81 MPa and 2900 K, designed for 10 kPa outside. It was run from the DXF, without
Fluent's mesh or solutions, so there is nothing of Fluent's to set it against. Vacuum thrust is the thrust with nothing outside; with an
ambient pressure `p` it is that less `p` times the exit's area, 0.12683 m².

| Run | Cells in the nozzle | Mass flow, kg/s | Vacuum thrust, N | Exit pressure, Pa | Exit speed, m/s | State |
|---|---|---|---|---|---|---|
| One-dimensional theory | | 12.682 | 33 595 | 10 000 | 2549 | |
| No friction, nozzle alone, second order | 4 mm | 11.426 | 30 047 | 9078 | 2549 | declared converged |
| | 2 mm | 11.600 | 30 517 | 9171 | 2551 | declared converged |
| | 1 mm | 11.549 | 30 400 | 9055 | 2554 | declared converged |
| Same, first order | 4 mm | 11.612 | 30 454 | 9487 | 2539 | declared converged |
| | 2 mm | 11.666 | 30 633 | 9421 | 2543 | declared converged |
| | 1 mm | 11.632 | 30 583 | 9258 | 2549 | declared converged |
| Friction (Spalart-Allmaras), small box of air at 10 kPa, second order | 4 mm | 11.522 | 29 960 | 10 296 | 2491 | nozzle steady, not declared |
| | 2 mm | 11.577 | 30 135 | 10 271 | 2491 | nozzle steady, not declared |
| | 1 mm | 11.515 | 30 006 | 10 102 | 2489 | nozzle steady to 0.1 % from iteration 2000 to 4000, not declared |

- **The mass flow is 0.90 to 0.92 of the theory's** in every run. The throat has sharp corners, which is the likely reason; no published
  measurement of this shape has been found to check it.
- **Friction costs 1.3 % of the vacuum thrust** with 1 mm and with 2 mm cells, and 0.3 % with 4 mm, where it cannot be told from the mesh's own
  error. The first cell at the wall is the mesh's, with wall functions, so take the figure with care.
- **The air outside does not reach the nozzle's walls.** With the whole box of air, first order and 4 mm cells, at 10, 20, 30 and 40 kPa
  the mass flow is 11.548 to 11.550 kg/s and the vacuum thrust 29 925 to 29 930 N.
- **The gas does not separate from the wall in any of them.** Tests of rocket engines suggest it could at 40 kPa: the wall pressure by the
  exit is 0.25 of the ambient one, and engines at similar Mach numbers separated at about 0.31
  ([NASA TM X-64890](https://ntrs.nasa.gov/citations/19750003989)). With 4 mm cells and wall functions the runs do not settle it.
- **The jets had not settled** after 2000 to 3500 iterations. Without friction the air goes in and out of the box for ever, so that nozzle is run
  alone.

## Next cycles, by impact

1. Why the jet's edge holds less turbulence than Fluent's and what keeps the outside air moving, until the solver
   declares the case converged.
2. The mass flow of the drawn nozzles, 5 to 10 % under the theory, checked against an independent solution or a measurement. In the
   practice's nozzle Fluent gives the same flow as Vortia.
3. A layer of thin cells at the walls of a drawn nozzle, and whether the gas separates at 30 and 40 kPa with it.
4. The case in the application window.
