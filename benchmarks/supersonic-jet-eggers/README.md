# Eggers' supersonic jet

A round jet of cold air at Mach 2.22 leaves a nozzle at the pressure of the still air around it.
It has no shocks, so its opening is the turbulence model's work alone. This is the published
measurement used to judge the jet of `vortiaCentralFoam` in the nozzle practice, whose stored
Fluent solutions stop before the far jet settles
([`docs/ANSYS_NOZZLE_PRACTICE.md`](../../docs/ANSYS_NOZZLE_PRACTICE.md)).

**Level:** comparison with an experiment. Not a validation: the models miss it, and the results
below say by how much.

## Reference data

J. M. Eggers, *Velocity Profiles and Eddy Viscosity Distributions Downstream of a Mach 2.22 Nozzle
Exhausting to Quiescent Air*, NASA TN D-3601, 1966
([report](https://www.grc.nasa.gov/www/wind/valid/axinoz/NASA-TN-D-3601.pdf), a work of the US
government). `reference/axis_speed.csv` holds the speed on the axis over the exit speed against the
distance over the exit radius, read from the report's tables.

| | |
|---|---|
| Exit radius r1 | 12.7889 mm |
| Exit speed, temperature | 538 m/s, 147.2 K (total 292 K) |
| Still air | 101 325 Pa, 292 K |

## Running it

```bash
python3 make_case.py /tmp/jet --model kOmegaSST        # or SpalartAllmaras, the default
vortia blockmesh /tmp/jet && vortia setfields /tmp/jet
vortia solve /tmp/jet                                   # 20 000 iterations, hours on the full mesh
vortia export /tmp/jet csv /tmp/jet.csv 20000
python3 compare.py /tmp/jet.csv
```

`--level 0.5` halves the cells in each direction and runs about four times as fast; give the same
level to `compare.py`. `--flux HLLC` changes the flux scheme and `--compressibility Wilcox` or
`SuzenHoffmann` turns on a correction of k-omega SST.

## Known differences from the test

- The exit profile is uniform: the nozzle and its boundary layer are not in the mesh.
- The turbulence at the exit was not measured; `case/0` sets a low value.

## Results (2026-12-22 and 23, Vortia 0.39.0 and 0.39.1, Linux)

Speed on the axis over the exit speed, and radius where the speed is half the axis's, both against
the distance over the exit radius. Full mesh, 260 by 146 cells, `Kurganov` unless said.

| Run | Core ends (0.99) | x/r1 26.9 | 43.9 | 52.0 | 61.6 | Half radius at 94.9 | at 121.3 | Mean difference on the axis, points |
|---|---|---|---|---|---|---|---|---|
| **Measured** | 23 to 25 | **0.941** | **0.664** | **0.557** | **0.453** | **6.26** | **8.38** | |
| k-omega SST with `SuzenHoffmann` | 22.5 | 0.965 | 0.642 | 0.522 | 0.418 | 7.09 | 9.89 | 2.7 |
| k-omega SST | 17.8 | 0.718 | 0.444 | 0.376 | 0.319 | 8.11 | 10.06 | 19.0 |
| Spalart-Allmaras | 17.4 | 0.724 | 0.431 | 0.356 | 0.293 | 9.10 | 11.28 | 20.0 |
| *Half mesh:* k-omega SST with `SuzenHoffmann` | 14.8 | 0.878 | 0.581 | 0.478 | 0.388 | 7.33 | 9.87 | 7.0 |
| *Half mesh:* k-omega SST with `Wilcox` | 13.2 | 0.800 | 0.473 | 0.385 | 0.316 | 8.24 | 10.22 | 15.5 |
| *Half mesh:* k-omega SST | 12.2 | 0.689 | 0.391 | 0.322 | 0.267 | 9.62 | 11.99 | 23.7 |
| *Half mesh:* Spalart-Allmaras | 15.4 | 0.843 | 0.449 | 0.343 | 0.267 | 10.30 | 13.25 | 16.0 |
| *Half mesh:* the same with `HLLC` | 16.6 | 0.663 | 0.386 | 0.312 | 0.247 | 12.31 | 16.49 | 25.1 |

Each run went on for 5000 to 8000 iterations at `maxCo 2` from the state an earlier run had reached
with the implicit step of 0.37.0, which settled on a wrong flow (see the nozzle practice's page).
None met the solver's convergence criterion: they are called settled because the table's values
stopped moving. Spalart-Allmaras on the full mesh is the exception: past 40 radii it was still losing
about 0.01 every thousand iterations.

**Corrected on 2026-12-23.** The first row now comes from a longer run, whose last 10 000 iterations have the
corrections of 0.39.1: the mass and the equations meet their tolerances and nothing in the table moved between 18 000
and 22 000. The first version of this page gave 6.58 and 8.61 for its half radii: the far jet had not
settled yet, although the axis had. The other rows of the full mesh were not continued, so their half radii may be too small as
well. The half mesh, run to declared convergence, only goes from 7.33 and 9.87 to 7.35 and 10.07.

- **With Suzen and Hoffmann's correction the jet is close to the test**: within 3 points on the axis
  up to 44 radii, and 13 to 18 % too wide far down. The mesh still counts: the half mesh is at 7 points.
- **Without it both models open the jet far too fast.** Spalart-Allmaras is known for it: NASA's own
  run of this jet with that model
  [also spreads faster than the measurement](https://www.grc.nasa.gov/www/wind/valid/axinoz/axinoz01/axinoz01.html).
  NASA found the same order between plain models and that family of corrections on this jet
  ([Pandya, Abdol-Hamid and
  Frink](https://ntrs.nasa.gov/api/citations/20090007628/downloads/20090007628.pdf)).
- Wilcox's correction acts less, as it only starts once the eddies pass a Mach number of 0.25.
- With `maxCo 5` and `maxDiffusionCo 5` the core swings for ever with Spalart-Allmaras and with the
  corrected k-omega SST (pressure waves up to 22 kPa); lowering either, to 2 or to 0.5, stops it. Why is not known.
