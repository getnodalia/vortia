# Supersonic nozzle

`nozzle.dxf` is the half section of a convergent-divergent nozzle in millimetres: chamber radius
40, throat radius 20, exit radius 48.99 (area ratio 6), 12° divergent. Its layers name the edges:
`INLET`, the wall pieces, `EXIT` and `AXIS`. The drawing was made for this example.

```sh
vortia new region case nozzle.dxf total-pressure=2e6 total-temperature=600 back-pressure=30000 cell-size=2
vortia solve case
```

Quasi-one-dimensional reference written to `case/quasi1d.json`: exit Mach 3.365, exit pressure
31 751 Pa, 0.05758 kg/s through the 5° wedge. Measured with Vortia 0.39.0 on Linux: 0.05478 kg/s
(−4.9 %) on 2064 cells, converged in 7 s. What the difference is and the limits of the case are in
[`docs/SUPERSONIC_NOZZLE.md`](../../docs/SUPERSONIC_NOZZLE.md).
