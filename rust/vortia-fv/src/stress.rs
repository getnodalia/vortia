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
    let mut g = vec![[[0.0; 3]; 3]; mesh.n_cells()];
    let sf = &fv.geo.face_areas;
    let own = mesh.owner();
    let cell = |c: Option<&usize>| c.and_then(|&c| u.get(c)).copied().unwrap_or_default();
    for (f, (&o, &n)) in own.iter().zip(mesh.neighbour()).enumerate() {
        let (Some(&w), Some(&s)) = (fv.weights.get(f), sf.get(f)) else {
            continue;
        };
        let (p, q) = (cell(Some(&o)), cell(Some(&n)));
        // `w·P + (1 − w)·N`, as for the scalar gradient.
        let face = Vec3::new(
            w * p.x + (1.0 - w) * q.x,
            w * p.y + (1.0 - w) * q.y,
            w * p.z + (1.0 - w) * q.z,
        );
        let t = outer(s, face);
        if let Some(go) = g.get_mut(o) {
            *go = zip_with(go, &t, |a, b| a + b);
        }
        if let Some(gn) = g.get_mut(n) {
            *gn = zip_with(gn, &t, |a, b| a - b);
        }
    }
    let boundary = bc.face_values(mesh, u);
    let n_internal = mesh.n_internal_faces();
    for (k, v) in boundary.iter().enumerate() {
        let f = n_internal + k;
        let (Some(v), Some(&s), Some(&o)) = (v, sf.get(f), own.get(f)) else {
            continue;
        };
        if let Some(go) = g.get_mut(o) {
            *go = zip_with(go, &outer(s, *v), |a, b| a + b);
        }
    }
    for (gc, &vol) in g.iter_mut().zip(fv.volumes()) {
        *gc = zip_with(gc, &[[vol; 3]; 3], |a, b| a / b);
    }
    if let GradScheme::CellLimited(k) = scheme {
        limit_cells(mesh, fv, u, &boundary, &mut g, k);
    }
    if scheme == GradScheme::SkewCorrected {
        correct_skewness(mesh, fv, &mut g);
    }

    let mut out = Vec::with_capacity(boundary.len());
    for (index, (patch, cond)) in mesh.patches().iter().zip(&bc.conditions).enumerate() {
        for (i, f) in patch.faces().enumerate() {
            if patch.kind == PatchKind::Empty {
                out.push(None);
                continue;
            }
            let c = own.get(f).copied();
            let mut gc = c.and_then(|c| g.get(c)).copied().unwrap_or_default();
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
            let inside = cell(c.as_ref());
            let sn = match cond {
                _ if unevaluated.contains(&index) => Vec3::default(),
                VectorBc::FixedValue(v) => {
                    let dc = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
                    let b = v.get(i).copied().unwrap_or_default();
                    Vec3::new(
                        dc * (b.x - inside.x),
                        dc * (b.y - inside.y),
                        dc * (b.z - inside.z),
                    )
                }
                VectorBc::ZeroGradient | VectorBc::Empty => Vec3::default(),
                VectorBc::Wedge { cell_t, .. } => {
                    let dc = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
                    VectorBc::wedge_sn_grad(cell_t, inside, dc)
                }
                VectorBc::Slip { normals } => {
                    let dc = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
                    VectorBc::slip_sn_grad(normals, i, inside, dc)
                }
                VectorBc::Mixed { mask, ref_value } => {
                    let dc = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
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
            out.push(Some(zip_with(&gc, &fix, |a, b| a + b)));
        }
    }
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
        for ((&o, &n), (&s, v)) in mesh
            .owner()
            .iter()
            .zip(mesh.neighbour())
            .zip(fv.geo.face_areas.iter().zip(moved))
        {
            let t = outer(s, v);
            for (c, sign) in [(o, 1.0), (n, -1.0)] {
                if let (Some(x), Some(&vol)) = (next.get_mut(c), fv.volumes().get(c)) {
                    let scale = sign / vol;
                    *x = zip_with(x, &t, |a, b| a + b * scale);
                }
            }
        }
        *g = next;
    }
}

/// What `skewCorrected` adds to the linear face value of a vector on every
/// internal face, from its cells' gradient tensors.
pub(crate) fn skew_correction(mesh: &PolyMesh, fv: &FvGeometry, g: &[Tensor]) -> Vec<Vec3> {
    mesh.owner()
        .iter()
        .zip(mesh.neighbour())
        .enumerate()
        .map(
            |(f, (&o, &n))| match (fv.skew_vecs.get(f), fv.weights.get(f), g.get(o), g.get(n)) {
                (Some(&k), Some(&w), Some(p), Some(q)) => {
                    dot(k, &zip_with(p, q, |p, q| w * (p - q) + q))
                }
                _ => Vec3::default(),
            },
        )
        .collect()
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
        let cells: Vec<f64> = u.iter().map(|&v| pick(v)).collect();
        let edge: Vec<Option<f64>> = boundary.iter().map(|v| v.map(pick)).collect();
        let grad: Vec<Vec3> = g
            .iter()
            .map(|t| {
                let [x, y, z] = *t;
                Vec3::new(
                    x.get(j).copied().unwrap_or(0.0),
                    y.get(j).copied().unwrap_or(0.0),
                    z.get(j).copied().unwrap_or(0.0),
                )
            })
            .collect();
        let limiter = limited::cell_limiter(mesh, fv, &cells, &edge, &grad, k);
        for (t, l) in g.iter_mut().zip(limiter) {
            for row in t.iter_mut() {
                if let Some(x) = row.get_mut(j) {
                    *x *= l;
                }
            }
        }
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
    let cf = &fv.geo.face_centres;
    mesh.owner()
        .iter()
        .zip(mesh.neighbour())
        .enumerate()
        .map(|(f, (&o, &n))| {
            let up = if phi.get(f).copied().unwrap_or(0.0) > 0.0 {
                o
            } else {
                n
            };
            match (centres.get(up), cf.get(f), g.get(up)) {
                (Some(&c), Some(&face), Some(t)) => dot(face - c, t),
                _ => Vec3::default(),
            }
        })
        .collect()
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
    let (cells, boundary) = grad_with(scheme, mesh, fv, bc, u, unevaluated);
    let stress = |t: &Tensor, nu: f64| zip_with(&dev2_transpose(t), &[[nu; 3]; 3], |a, n| n * a);
    let cells = cells.iter().zip(nu).map(|(t, &n)| stress(t, n)).collect();
    let boundary = boundary
        .iter()
        .zip(nu_boundary)
        .map(|(t, n)| match (t, n) {
            (Some(t), Some(n)) => Some(stress(t, *n)),
            _ => None,
        })
        .collect();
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
    let mut out = Vec::with_capacity(mesh.n_faces());
    for (f, (&o, &n)) in mesh.owner().iter().zip(mesh.neighbour()).enumerate() {
        let (Some(&w), Some(&s), Some(p), Some(q)) =
            (fv.weights.get(f), sf.get(f), cells.get(o), cells.get(n))
        else {
            out.push(Vec3::default());
            continue;
        };
        let face = zip_with(p, q, |p, q| w * (p - q) + q);
        out.push(dot(s, &face));
    }
    let n_internal = mesh.n_internal_faces();
    for (k, t) in boundary.iter().enumerate() {
        out.push(match (t, sf.get(n_internal + k)) {
            (Some(t), Some(&s)) => dot(s, t),
            _ => Vec3::default(),
        });
    }
    out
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
    let own = mesh.owner();
    let mut div = vec![Vec3::default(); mesh.n_cells()];
    for (f, (&o, &n)) in own.iter().zip(mesh.neighbour()).enumerate() {
        let Some(&flux) = flux.get(f) else { continue };
        if let Some(d) = div.get_mut(o) {
            *d = *d + flux;
        }
        if let Some(d) = div.get_mut(n) {
            *d = *d - flux;
        }
    }
    let n_internal = mesh.n_internal_faces();
    for (k, t) in boundary.iter().enumerate() {
        let f = n_internal + k;
        if let (Some(_), Some(&o), Some(&flux)) = (t, own.get(f), flux.get(f))
            && let Some(d) = div.get_mut(o)
        {
            *d = *d + flux;
        }
    }
    for (d, &vol) in div.iter_mut().zip(fv.volumes()) {
        *d = Vec3::new(d.x / vol, d.y / vol, d.z / vol);
    }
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
