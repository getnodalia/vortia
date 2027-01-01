//! The explicit part of the viscous stress of a Newtonian fluid,
//! `∇·(ν dev2(∇Uᵀ))`, which `divDevReff` puts beside the implicit
//! `∇·(ν ∇U)`.
//!
//! Each step follows OpenFOAM's (GPL-3.0-or-later) floating-point order:
//! the Gauss gradient with its boundary values corrected to the patch's
//! normal gradient, then `dev2` of the transpose, then the divergence by
//! linear interpolation.

use vortia_core::Vec3;
use vortia_mesh::{PatchKind, PolyMesh};

use crate::fvgeom::{FvGeometry, mat_mul, transpose};
use crate::limited::{self, GradScheme};
use crate::par::{self, Side, leave, no_edges};
use crate::vector::{VectorBc, VectorBoundary};

/// A second-rank tensor, row by row: `t[i][j]`.
pub type Tensor = [[f64; 3]; 3];

/// `a ⊗ b`.
fn outer(a: Vec3, b: Vec3) -> Tensor {
    let (a, b) = ([a.x, a.y, a.z], [b.x, b.y, b.z]);
    let mut t = [[0.0; 3]; 3];
    for (row, &ai) in t.iter_mut().zip(&a) {
        for (cell, &bj) in row.iter_mut().zip(&b) {
            *cell = ai * bj;
        }
    }
    t
}

fn zip_with(a: &Tensor, b: &Tensor, f: impl Fn(f64, f64) -> f64) -> Tensor {
    let mut t = [[0.0; 3]; 3];
    for ((row, ra), rb) in t.iter_mut().zip(a).zip(b) {
        for ((cell, &x), &y) in row.iter_mut().zip(ra).zip(rb) {
            *cell = f(x, y);
        }
    }
    t
}

/// `w (p − q) + q`: a tensor on a face between two cells.
pub(crate) fn between(p: &Tensor, q: &Tensor, w: f64) -> Tensor {
    zip_with(p, q, |p, q| w * (p - q) + q)
}

/// `v & t`: `Σᵢ vᵢ tᵢⱼ`, summed in OpenFOAM's order.
pub(crate) fn dot(v: Vec3, t: &Tensor) -> Vec3 {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = *t;
    Vec3::new(
        v.x * xx + v.y * yx + v.z * zx,
        v.x * xy + v.y * yy + v.z * zy,
        v.x * xz + v.y * yz + v.z * zz,
    )
}

/// `T · g · Tᵀ`.
fn turn(t: &Tensor, g: &Tensor) -> Tensor {
    mat_mul(&mat_mul(t, g), &transpose(t))
}

/// `dev2(tᵀ)`: the transpose less two thirds of its trace on the diagonal.
fn dev2_transpose(t: &Tensor) -> Tensor {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = *t;
    let third = (2.0 / 3.0) * (xx + yy + zz);
    [
        [xx - third, yx, zx],
        [xy, yy - third, zy],
        [xz, yz, zz - third],
    ]
}

/// The Gauss gradient of `u` in each cell, and on each boundary face (`None`
/// on empty faces) the cell's gradient with its normal part replaced by
/// the patch's normal gradient, as `gaussGrad::correctBoundaryConditions`
/// does.
pub fn grad(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &VectorBoundary,
    u: &[Vec3],
) -> (Vec<Tensor>, Vec<Option<Tensor>>) {
    grad_with(scheme, mesh, fv, bc, u, &[])
}

/// The Gauss gradient of `u` in each cell, its boundary values given.
fn gauss(mesh: &PolyMesh, fv: &FvGeometry, u: &[Vec3], boundary: &[Option<Vec3>]) -> Vec<Tensor> {
    let mut g = par::blank(mesh.n_cells());
    let sf = &fv.geo.face_areas;
    let n_internal = mesh.n_internal_faces();
    let volumes = fv.volumes();
    let cell = |c: usize| u.get(c).copied().unwrap_or_default();
    // `w·P + (1 − w)·N`, as for the scalar gradient.
    let face = |w: f64, p: Vec3, q: Vec3| {
        Vec3::new(
            w * p.x + (1.0 - w) * q.x,
            w * p.y + (1.0 - w) * q.y,
            w * p.z + (1.0 - w) * q.z,
        )
    };
    par::scatter(
        mesh.addressing(),
        &mut g,
        leave,
        |f, o, n| {
            let (Some(&w), Some(&s)) = (fv.weights.get(f), sf.get(f)) else {
                return Tensor::default();
            };
            outer(s, face(w, cell(o), fv.seen(f, cell(n))))
        },
        |g, t, side| match side {
            Side::Owner => *g = zip_with(g, t, |a, b| a + b),
            Side::Neighbour => *g = zip_with(g, t, |a, b| a - b),
        },
        Some(|g: &mut Tensor, k: usize| {
            if let (Some(Some(v)), Some(&s)) = (boundary.get(k), sf.get(n_internal + k)) {
                *g = zip_with(g, &outer(s, *v), |a, b| a + b);
            }
        }),
        |c, g| {
            let vol = volumes.get(c).copied().unwrap_or(1.0);
            for x in g.iter_mut().flatten() {
                *x /= vol;
            }
        },
    );
    let of = |c: Option<&usize>| c.map_or_else(Vec3::default, |&c| cell(c));
    let given = |f: usize| {
        let (p, q) = (of(mesh.owner().get(f)), of(mesh.neighbour().get(f)));
        let w = fv.weights.get(f).copied().unwrap_or(0.5);
        outer(
            sf.get(f).copied().unwrap_or_default(),
            face(w, p, fv.seen(f, q)),
        )
    };
    fv.mend(mesh, &mut g, given, |c| -1.0 / fv.volume(c));
    g
}

/// [`grad`] where the patches in `unevaluated` have a normal gradient of
/// zero whatever their face values are: a `directionMixed` condition that
/// has not been updated yet holds the `value` of its file but no value
/// fraction, so its `snGrad` is zero.
pub fn grad_with(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &VectorBoundary,
    u: &[Vec3],
    unevaluated: &[usize],
) -> (Vec<Tensor>, Vec<Option<Tensor>>) {
    let boundary = bc.face_values(mesh, u);
    let mut g = gauss(mesh, fv, u, &boundary);
    let sf = &fv.geo.face_areas;
    if let GradScheme::CellLimited(k) = scheme {
        limit_cells(mesh, fv, u, &boundary, &mut g, k);
    }
    if scheme == GradScheme::SkewCorrected {
        correct_skewness(mesh, fv, &mut g);
    }

    let out = par::edges(mesh, |e| {
        let (i, f) = (e.i, e.face);
        let cond = bc.conditions.get(e.patch)?;
        if mesh.patches().get(e.patch)?.kind == PatchKind::Empty {
            return None;
        }
        let mut gc = g.get(e.cell).copied().unwrap_or_default();
        // A wedge's gradient field takes the wedge condition too: the
        // cell's tensor turned onto the side, `T · g · Tᵀ`.
        if let VectorBc::Wedge { face_t, .. } = cond {
            gc = turn(face_t, &gc);
        }
        // A slip face takes the mean of the tensor and its mirror image.
        if let VectorBc::Slip { normals } = cond {
            let n = normals.get(i).copied().unwrap_or_default();
            // `I − 2 n nᵀ`.
            let mirror = [
                [1.0 - 2.0 * n.x * n.x, -2.0 * n.x * n.y, -2.0 * n.x * n.z],
                [-2.0 * n.y * n.x, 1.0 - 2.0 * n.y * n.y, -2.0 * n.y * n.z],
                [-2.0 * n.z * n.x, -2.0 * n.z * n.y, 1.0 - 2.0 * n.z * n.z],
            ];
            let image = turn(&mirror, &gc);
            gc = zip_with(&gc, &image, |a, b| 0.5 * (a + b));
        }
        let s = sf.get(f).copied().unwrap_or_default();
        let mag = fv.mag_sf.get(f).copied().unwrap_or(1.0);
        let n = Vec3::new(s.x / mag, s.y / mag, s.z / mag);
        let inside = u.get(e.cell).copied().unwrap_or_default();
        let dc = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
        let sn = match cond {
            _ if unevaluated.contains(&e.patch) => Vec3::default(),
            VectorBc::FixedValue(v) => {
                let b = v.get(i).copied().unwrap_or_default();
                Vec3::new(
                    dc * (b.x - inside.x),
                    dc * (b.y - inside.y),
                    dc * (b.z - inside.z),
                )
            }
            VectorBc::ZeroGradient | VectorBc::Empty => Vec3::default(),
            VectorBc::Wedge { cell_t, .. } => VectorBc::wedge_sn_grad(cell_t, inside, dc),
            VectorBc::Slip { normals } => VectorBc::slip_sn_grad(normals, i, inside, dc),
            VectorBc::Mixed { mask, ref_value } => {
                let m = mask.get(i).copied().unwrap_or_default();
                let r = ref_value.get(i).copied().unwrap_or_default();
                Vec3::new(
                    dc * m.x * (r.x - inside.x),
                    dc * m.y * (r.y - inside.y),
                    dc * m.z * (r.z - inside.z),
                )
            }
        };
        let normal = dot(n, &gc);
        let fix = outer(n, sn - normal);
        Some(zip_with(&gc, &fix, |a, b| a + b))
    });
    (g, out)
}

/// Turns the `Gauss linear` gradient of a vector into the `skewCorrected`
/// one: the face values moved to the centres of the faces with the gradient
/// itself.
pub(crate) fn correct_skewness(mesh: &PolyMesh, fv: &FvGeometry, g: &mut Vec<Tensor>) {
    let plain = g.clone();
    for _ in 0..limited::SKEW_SWEEPS {
        let moved = skew_correction(mesh, fv, g);
        let mut next = plain.clone();
        par::scatter(
            mesh.addressing(),
            &mut next,
            leave,
            |f, o, n| {
                let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
                (outer(s, moved.get(f).copied().unwrap_or_default()), o, n)
            },
            |x, (t, o, n), side| {
                let (c, sign) = match side {
                    Side::Owner => (*o, 1.0),
                    Side::Neighbour => (*n, -1.0),
                };
                if let Some(&vol) = fv.volumes().get(c) {
                    let scale = sign / vol;
                    *x = zip_with(x, t, |a, b| a + b * scale);
                }
            },
            no_edges(),
            leave,
        );
        let given = |f: usize| {
            let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
            outer(s, moved.get(f).copied().unwrap_or_default())
        };
        fv.mend(mesh, &mut next, given, |c| -1.0 / fv.volume(c));
        *g = next;
    }
}

/// What `skewCorrected` adds to the linear face value of a vector on every
/// internal face, from its cells' gradient tensors.
pub(crate) fn skew_correction(mesh: &PolyMesh, fv: &FvGeometry, g: &[Tensor]) -> Vec<Vec3> {
    par::inner(mesh, |f, o, n| {
        match (fv.skew_vecs.get(f), fv.weights.get(f), g.get(o), g.get(n)) {
            (Some(&k), Some(&w), Some(p), Some(&q)) => dot(k, &between(p, &fv.seen(f, q), w)),
            _ => Vec3::default(),
        }
    })
}

/// `cellLimited` on a vector: each component is limited as a scalar, and
/// scales its column of the gradient tensor (`g[i][j] = ∂ᵢ uⱼ`).
pub(crate) fn limit_cells(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    u: &[Vec3],
    boundary: &[Option<Vec3>],
    g: &mut [Tensor],
    k: f64,
) {
    for j in 0..3 {
        let pick = |v: Vec3| match j {
            0 => v.x,
            1 => v.y,
            _ => v.z,
        };
        let cells = par::map(u.len(), |c| u.get(c).map_or(0.0, |&v| pick(v)));
        let edge: Vec<Option<f64>> = boundary.iter().map(|v| v.map(pick)).collect();
        let column = |t: &Tensor| {
            let [x, y, z] = *t;
            Vec3::new(
                x.get(j).copied().unwrap_or(0.0),
                y.get(j).copied().unwrap_or(0.0),
                z.get(j).copied().unwrap_or(0.0),
            )
        };
        let grad = par::map(g.len(), |c| g.get(c).map(column).unwrap_or_default());
        let held = |c: usize| u.get(c).copied().unwrap_or_default();
        let beside = |f, o, n| (pick(fv.back(f, held(o))), pick(fv.seen(f, held(n))));
        let limiter = limited::cell_limiter_beside(mesh, fv, &cells, &edge, &grad, k, beside);
        par::each(g, |c, t| {
            let l = limiter.get(c).copied().unwrap_or(1.0);
            for row in t.iter_mut() {
                if let Some(x) = row.get_mut(j) {
                    *x *= l;
                }
            }
        });
    }
}

/// `linearUpwind`'s correction of a vector's upwind face value on every
/// internal face: `(C_f − C_up) · ∇u_up`, from the cells' gradient tensors.
pub fn linear_upwind_correction(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    phi: &[f64],
    g: &[Tensor],
) -> Vec<Vec3> {
    let centres = &fv.geo.cell_centres;
    par::inner(mesh, |f, o, n| {
        let owner = phi.get(f).copied().unwrap_or(0.0) > 0.0;
        let up = if owner { o } else { n };
        match (centres.get(up), fv.face_centre_from(f, !owner), g.get(up)) {
            (Some(&c), Some(face), Some(t)) if owner => dot(face - c, t),
            (Some(&c), Some(face), Some(t)) => fv.seen(f, dot(face - c, t)),
            _ => Vec3::default(),
        }
    })
}

/// `dev(twoSymm(g)) && g`: what `ν_t` multiplies in the production of
/// turbulent kinetic energy, `G = ν_t (dev(twoSymm(∇U)) && ∇U)`.
pub fn production(g: &Tensor) -> f64 {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = *g;
    let (sxx, sxy, sxz) = (2.0 * xx, xy + yx, xz + zx);
    let (syy, syz, szz) = (2.0 * yy, yz + zy, 2.0 * zz);
    let third = (1.0 / 3.0) * (sxx + syy + szz);
    let (sxx, syy, szz) = (sxx - third, syy - third, szz - third);
    sxx * xx + sxy * xy + sxz * xz + sxy * yx + syy * yy + syz * yz + sxz * zx + syz * zy + szz * zz
}

/// `ν dev2(T(fvc::grad(U)))` in each cell and on each boundary face (`None`
/// on empty faces), for `nu` in every cell and on every boundary face: the
/// `tauMC` of `rhoCentralFoam`.
pub fn dev2_stress(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &VectorBoundary,
    u: &[Vec3],
    nu: &[f64],
    nu_boundary: &[Option<f64>],
) -> (Vec<Tensor>, Vec<Option<Tensor>>) {
    dev2_stress_with(scheme, mesh, fv, bc, u, nu, nu_boundary, &[])
}

/// [`dev2_stress`] where the patches in `unevaluated` have a normal gradient
/// of zero, as for [`grad_with`].
#[allow(clippy::too_many_arguments)]
pub fn dev2_stress_with(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &VectorBoundary,
    u: &[Vec3],
    nu: &[f64],
    nu_boundary: &[Option<f64>],
    unevaluated: &[usize],
) -> (Vec<Tensor>, Vec<Option<Tensor>>) {
    dev2_stress_of(
        &grad_with(scheme, mesh, fv, bc, u, unevaluated),
        nu,
        nu_boundary,
    )
}

/// [`dev2_stress_with`] of a gradient already worked out, in the cells and on
/// the boundary faces.
pub fn dev2_stress_of(
    (cells, boundary): &(Vec<Tensor>, Vec<Option<Tensor>>),
    nu: &[f64],
    nu_boundary: &[Option<f64>],
) -> (Vec<Tensor>, Vec<Option<Tensor>>) {
    let stress = |t: &Tensor, nu: f64| zip_with(&dev2_transpose(t), &[[nu; 3]; 3], |a, n| n * a);
    let cells = par::map(cells.len().min(nu.len()), |c| {
        match (cells.get(c), nu.get(c)) {
            (Some(t), Some(&n)) => stress(t, n),
            _ => Tensor::default(),
        }
    });
    let boundary = par::map(boundary.len().min(nu_boundary.len()), |k| {
        match (boundary.get(k), nu_boundary.get(k)) {
            (Some(Some(t)), Some(Some(n))) => Some(stress(t, *n)),
            _ => None,
        }
    });
    (cells, boundary)
}

/// `Sf & ψ_f` on every face for a tensor field: the cells' values
/// interpolated linearly inside, the boundary values (zero on empty faces)
/// on the boundary: `fvc::dotInterpolate(Sf, T)`.
pub fn dot_interpolate_tensor(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[Tensor],
    boundary: &[Option<Tensor>],
) -> Vec<Vec3> {
    let sf = &fv.geo.face_areas;
    let n_internal = mesh.n_internal_faces();
    par::live_faces(
        mesh,
        |f, o, n| match (fv.weights.get(f), sf.get(f), cells.get(o), cells.get(n)) {
            (Some(&w), Some(&s), Some(p), Some(&q)) => dot(s, &between(p, &fv.seen(f, q), w)),
            _ => Vec3::default(),
        },
        |e| match (boundary.get(e.face - n_internal), sf.get(e.face)) {
            (Some(Some(t)), Some(&s)) => dot(s, t),
            _ => Vec3::default(),
        },
    )
}

/// `fvc::div(ν dev2(T(fvc::grad(U))))` with the gradient `scheme`, per cell, for
/// `nu` in every cell and on every boundary face (`None` on empty faces).
///
/// A face the flow slips along (`slip`, `symmetry`) pulls only along its
/// normal: it has no friction. The boundary gradient keeps the cell's
/// `∂U_n/∂t`, which is zero on such a face and is not half a cell away from
/// it, so taking the whole of it, as OpenFOAM does, brakes the flow with an
/// error of first order in the cell size.
pub fn div_dev2_grad_t(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &VectorBoundary,
    u: &[Vec3],
    nu: &[f64],
    nu_boundary: &[Option<f64>],
) -> Vec<Vec3> {
    let (cells, boundary) = dev2_stress(scheme, mesh, fv, bc, u, nu, nu_boundary);
    let mut flux = dot_interpolate_tensor(mesh, fv, &cells, &boundary);
    for (i, patch) in mesh.patches().iter().enumerate() {
        for (k, f) in patch.faces().enumerate() {
            if let (Some(n), Some(x)) = (bc.slip_normal(i, k), flux.get_mut(f)) {
                *x = n * n.dot(*x);
            }
        }
    }
    let n_internal = mesh.n_internal_faces();
    let through = |f: usize| flux.get(f).copied().unwrap_or_default();
    let mut div: Vec<Vec3> = par::blank(mesh.n_cells());
    par::scatter(
        mesh.addressing(),
        &mut div,
        leave,
        |f, _, _| through(f),
        |d, &flux, side| match side {
            Side::Owner => *d = *d + flux,
            Side::Neighbour => *d = *d - flux,
        },
        Some(|d: &mut Vec3, k: usize| {
            if let Some(Some(_)) = boundary.get(k) {
                *d = *d + through(n_internal + k);
            }
        }),
        |c, d| {
            let vol = fv.volumes().get(c).copied().unwrap_or(1.0);
            *d = Vec3::new(d.x / vol, d.y / vol, d.z / vol);
        },
    );
    fv.mend(mesh, &mut div, through, |c| -1.0 / fv.volume(c));
    div
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev2_of_the_transpose() {
        let t = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]];
        let d = dev2_transpose(&t);
        assert_eq!(d[0][1], 4.0);
        assert_eq!(d[1][0], 2.0);
        assert_eq!(d[0][0], 1.0 - 10.0);
        assert_eq!(dot(Vec3::new(1.0, 0.0, 0.0), &t), Vec3::new(1.0, 2.0, 3.0));
        // Simple shear du/dy = 1: 2 S:S = 1.
        let shear = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
        assert_eq!(production(&shear), 1.0);
    }

    /// A Taylor-Green vortex slips along the sides of its box and has no divergence, so this part
    /// of its stress pushes on nothing. Kept whole on the sides, it braked the cells beside them by
    /// a quarter of `ν ∇²U`, however small they were.
    #[test]
    fn a_side_the_flow_slips_along_has_no_friction() {
        use std::f64::consts::PI;
        use vortia_core::Aabb;
        use vortia_mesh::blocks::structured_box_raw;

        let worst = |n: usize| {
            let bounds = Aabb {
                min: Vec3::default(),
                max: Vec3::new(PI, PI, 0.1),
            };
            let mut raw = structured_box_raw(bounds, [n, n, 1]).unwrap();
            for patch in raw.patches.iter_mut().filter(|p| p.name.starts_with('z')) {
                patch.kind = "empty".into();
                patch.groups = vec!["empty".into()];
            }
            let mesh = PolyMesh::from_raw(raw).unwrap();
            let fv = FvGeometry::new(&mesh);
            let geometry = vortia_mesh::MeshGeometry::compute(&mesh);
            let conditions: Vec<VectorBc> = mesh
                .patches()
                .iter()
                .map(|p| {
                    if p.name.starts_with('z') {
                        VectorBc::Empty
                    } else {
                        // What a `slip` or `symmetry` patch across an axis reads as.
                        let along = |f: usize| {
                            let area = geometry.face_areas[f];
                            let one = |c: f64| f64::from(c.abs() > 0.5 * area.norm());
                            Vec3::new(one(area.x), one(area.y), one(area.z))
                        };
                        VectorBc::Mixed {
                            mask: p.faces().map(along).collect(),
                            ref_value: vec![Vec3::default(); p.size],
                        }
                    }
                })
                .collect();
            let bc = VectorBoundary {
                turning: Vec::new(),
                assignable: vec![false; conditions.len()],
                conditions,
            };
            let u: Vec<Vec3> = geometry
                .cell_centres
                .iter()
                .map(|c| Vec3::new(c.x.sin() * c.y.cos(), -c.x.cos() * c.y.sin(), 0.0))
                .collect();
            let nu_boundary = vec![Some(1.0); mesh.n_faces() - mesh.n_internal_faces()];
            let nu = vec![1.0; mesh.n_cells()];
            div_dev2_grad_t(
                GradScheme::GaussLinear,
                &mesh,
                &fv,
                &bc,
                &u,
                &nu,
                &nu_boundary,
            )
            .iter()
            .map(|d| d.norm())
            .fold(0.0, f64::max)
        };
        assert!(worst(32) < 0.02, "{}", worst(32));
    }

    /// On a sheared cell the boundary gradient's normal part is the patch's
    /// normal gradient over the normal distance (½ here), not over the
    /// centre-to-face distance (√½).
    #[test]
    fn a_skewed_wall_takes_its_normal_gradient_over_the_normal_distance() {
        use vortia_core::Aabb;
        use vortia_mesh::blocks::structured_box_raw;

        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let mut raw = structured_box_raw(bounds, [1, 1, 1]).unwrap();
        for p in &mut raw.points {
            p.x += p.y;
        }
        let mesh = PolyMesh::from_raw(raw).unwrap();
        let fv = FvGeometry::new(&mesh);
        let conditions: Vec<VectorBc> = mesh
            .patches()
            .iter()
            .map(|p| match p.name.as_str() {
                "yMin" => VectorBc::FixedValue(vec![Vec3::new(1.0, 0.0, 0.0); p.size]),
                _ => VectorBc::ZeroGradient,
            })
            .collect();
        let bc = VectorBoundary {
            turning: Vec::new(),
            assignable: vec![false; conditions.len()],
            conditions,
        };
        let (_, faces) = grad(GradScheme::GaussLinear, &mesh, &fv, &bc, &[Vec3::default()]);
        let y_min = mesh.patch("yMin").unwrap();
        let k = y_min.start - mesh.n_internal_faces();
        let g = faces[k].unwrap();
        let normal = dot(Vec3::new(0.0, -1.0, 0.0), &g);
        assert!((normal.x - 2.0).abs() < 1e-12, "{normal:?}");
    }

    /// A patch that has not been evaluated yet (an outlet condition before
    /// its first update) has a normal gradient of zero, whatever value it
    /// holds.
    #[test]
    fn a_patch_not_yet_evaluated_has_no_normal_gradient() {
        use vortia_core::Aabb;
        use vortia_mesh::blocks::structured_box_raw;

        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let mesh = PolyMesh::from_raw(structured_box_raw(bounds, [1, 1, 1]).unwrap()).unwrap();
        let fv = FvGeometry::new(&mesh);
        let conditions: Vec<VectorBc> = mesh
            .patches()
            .iter()
            .map(|p| match p.name.as_str() {
                "yMin" => VectorBc::FixedValue(vec![Vec3::new(1.0, 0.0, 0.0); p.size]),
                _ => VectorBc::ZeroGradient,
            })
            .collect();
        let bc = VectorBoundary {
            turning: Vec::new(),
            assignable: vec![false; conditions.len()],
            conditions,
        };
        let index = mesh
            .patches()
            .iter()
            .position(|p| p.name == "yMin")
            .unwrap();
        let k = mesh.patch("yMin").unwrap().start - mesh.n_internal_faces();
        let u = [Vec3::default()];
        let normal = |unevaluated: &[usize]| {
            let (_, faces) = grad_with(GradScheme::GaussLinear, &mesh, &fv, &bc, &u, unevaluated);
            dot(Vec3::new(0.0, -1.0, 0.0), &faces[k].unwrap()).x
        };
        assert!((normal(&[]) - 2.0).abs() < 1e-12);
        assert!(normal(&[index]).abs() < 1e-12);
    }
}
