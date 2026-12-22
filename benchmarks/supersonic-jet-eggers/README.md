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

`--level 0.5` halves the cells in each direction and settles in 10 000 iterations; give the same
level to `compare.py`. `--flux HLLC` changes the flux scheme and `--compressibility Wilcox` or
`SuzenHoffmann` turns on a correction of k-omega SST.

## Known differences from the test

- The exit profile is uniform: the nozzle and its boundary layer are not in the mesh.
- The turbulence at the exit was not measured; `case/0` sets a low value.

## Results (2026-12-22, Vortia 0.38.0, Linux)

Speed on the axis over the exit speed, and radius where the speed is half the axis's, both against
the distance over the exit radius. Full mesh, 260 by 146 cells, `Kurganov` unless said.

| Run, last iteration | Core ends (0.99) | x/r1 26.9 | 43.9 | 52.0 | 61.6 | Half radius at 94.9 | at 121.3 |
|---|---|---|---|---|---|---|---|
| **Measured** | 23 to 25 | **0.941** | **0.664** | **0.557** | **0.453** | **6.26** | **8.38** |
| Spalart-Allmaras, 20 000 | 20.6 | 0.898 | 0.548 | 0.449 | 0.367 | 9.12 | 11.91 |
| The same with `HLLC`, 20 000 | 23.0 | 0.878 | 0.519 | 0.426 | 0.354 | 8.46 | 9.73 |
| k-omega SST, 6000 | 10.8 | 0.883 | 0.506 | 0.425 | 0.361 | 9.17 | 11.91 |
| k-omega SST with `SuzenHoffmann`, 8000 | 21.0 | 0.948 | 0.620 | 0.518 | 0.430 | 7.70 | 10.42 |
| *Half mesh, 10 000:* Spalart-Allmaras | 13.7 | 0.890 | 0.598 | 0.501 | 0.415 | 8.72 | 12.12 |
| *Half mesh:* k-omega SST | 11.3 | 0.790 | 0.497 | 0.424 | 0.362 | 9.15 | 11.67 |
| *Half mesh:* k-omega SST with `Wilcox` | 13.2 | 0.794 | 0.503 | 0.428 | 0.365 | 9.08 | 11.61 |
| *Half mesh:* k-omega SST with `SuzenHoffmann` | 13.7 | 0.851 | 0.575 | 0.490 | 0.417 | 7.84 | 10.36 |

The full-mesh k-omega SST runs started from the settled half-mesh solution, each cell giving its
values to four. None of the runs met the solver's convergence criterion: they are called settled
because the table's values stopped moving. The exceptions are the `HLLC` run past 60 radii, which
was still changing, and k-omega SST on the full mesh, whose core wavers around 0.99.

- Every model opens the jet more than the test. Spalart-Allmaras is known for it: NASA's own run of
  this jet with that model [also spreads faster than the measurement](https://www.grc.nasa.gov/www/wind/valid/axinoz/axinoz01/axinoz01.html).
- k-omega SST alone is no better, and Wilcox's correction barely acts: the eddies reach a Mach
  number of 0.29 and it starts at 0.25.
- Suzen and Hoffmann's correction leaves about a third of the gap on the axis, and almost none
  before 30 radii. NASA found the same
  with that family of corrections on this jet ([Pandya, Abdol-Hamid and
  Frink](https://ntrs.nasa.gov/api/citations/20090007628/downloads/20090007628.pdf)).
- The half mesh loses the core too early with every model; past 40 radii Spalart-Allmaras is
  nearer the test there than on the full mesh, so that agreement is an accident of the coarse mesh.
