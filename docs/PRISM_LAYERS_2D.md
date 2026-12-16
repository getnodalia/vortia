# Prism layers on the walls of a drawn region

A drawn region (`vortia new region`) can stack thin quadrilateral cells off every wall, so the
boundary layer is resolved with a small first cell without refining the whole region.

```sh
vortia new region case drawing.dxf speed=20 viscosity=1.5e-5 cell-size=20 far-cell-size=40 \
  physics=rans layers=6 first-layer=0.5 layer-growth=1.3
```

`layers` is the number of layers (0 or absent: none), `first-layer` the thickness of the one next
to the wall in mm, `layer-growth` how much thicker each is than the one before (1 to 2).
Layers are off by default. The wall edges are the ones whose layer in the drawing is a wall.

## How it is built

The wall is offset into the region by the total thickness (a mitre at every bend), the rest of
the region is meshed with the offset as its boundary, and the layers are built between the wall
and the offset on the very points the interior mesh ended up with there, so both meshes meet node
for node. Walls may be polylines and arcs, may turn by up to about 130° at a vertex, may form a
closed body in the stream, and may meet the inlet, outlet or symmetry edges. Layers too thick for
the geometry (thicker than the edge they would end on, or a bend too sharp) are refused with the
reason. The layer cells are quadrilaterals, so their faces stay orthogonal.

## Measured (the wind-tunnel example, RANS k-ω SST, 20 m/s)

| first layer | mean y+ on the wall (min – max) |
|---|---|
| none (wall cells of 20 mm) | 262 (101 – 528) |
| 0.5 mm, 6 layers, ×1.3 | 19.7 (2.1 – 38.9) |
| 0.15 mm, 6 layers, ×1.3 | 5.0 (0.7 – 11.4) |

y+ is proportional to the first layer: for wall functions (30 to 300) a first layer of about
1 mm gives a y+ around 40 on this case.

## Limits

- 2D drawn regions only (the 3D bodies have their own layers in `vortia-mesh::bodymesh`).
- Every wall segment gets the same layers; there is no per-wall setting.
- The layers do not shrink near a concave corner: a thick stack in a narrow gap is refused.
- Not yet used by `vortia study`.
