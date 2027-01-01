//! Vector fields: their boundary conditions, and matrices for an equation in
//! a vector such as the momentum equation.
//!
//! Derived from OpenFOAM's `fvMatrix` (`A`, `H`, `solveSegregated`), its
//! `gaussConvectionScheme`, `gaussLaplacianScheme` and `EulerDdtScheme`, and
//! the `fixedValue`, `noSlip`, `zeroGradient` and `empty` conditions
//! (OpenFOAM, Copyright (C) 2011-2017 OpenFOAM Foundation and OpenCFD Ltd.,
//! GPL-3.0-or-later).
//!
//! As in OpenFOAM, one scalar matrix serves all three components; what
//! differs per component lives in the source and in the boundary
//! coefficients, which are kept apart from the matrix so that `A` and `H`
//! (the pieces of the pressure–velocity coupling) can be formed from them.
//! A matrix here is OpenFOAM's sign: it represents `A ψ − source`, so a
//! Laplacian has a negative diagonal and enters an equation subtracted.

use vortia_core::Vec3;
use vortia_fields::{Data, MOVING_WALL, TURNING_WALL, Turn, VectorField};
use vortia_mesh::{MeshGeometry, Patch, PatchKind, PolyMesh};

use crate::bc::check_solvable;
use crate::error::{FvError, Result};
use crate::fvgeom::{FvGeometry, mat_mul, transform, transpose, wedge_face_rotation};
use crate::ldu::LduMatrix;
use crate::ops::{Interpolation, SnGrad, couple};
use crate::par::{self, Side, leave, no_edges};
use crate::reconstruct::gauss_grad_vector;
use crate::solve::Performance;
use crate::stress::{Tensor, correct_skewness, skew_correction};

/// The most times the components are solved in turn where some of the mesh's sides turn into each
/// other, and the part of the first residual that ends it.
const TURNED_SWEEPS: usize = 5;
const TURNED_LEFT: f64 = 0.1;

/// The internal faces across which vectors turn, each with the turn that takes the neighbour's
/// to the owner's.
fn turned_faces(mesh: &PolyMesh) -> impl Iterator<Item = (usize, Tensor)> + '_ {
    mesh.joined_faces().filter_map(|(f, a)| Some((f, a.turn?)))
}

#[derive(Debug, Clone, PartialEq)]
pub enum VectorBc {
    /// `fixedValue`, and `noSlip` as zero.
    FixedValue(Vec<Vec3>),
    ZeroGradient,
    /// The unused direction of a 2D case.
    Empty,
    /// OpenFOAM's `directionMixed` for a value fraction that is diagonal
    /// (`mask` holds 1 on the components that take `ref_value` and 0 on those
    /// with a zero gradient), as `pressureInletOutletVelocity` sets it where
    /// the flow comes in: the tangential part fixed, the normal part free.
    Mixed {
        mask: Vec<Vec3>,
        ref_value: Vec<Vec3>,
    },
    /// One side of an axisymmetric wedge: the face takes the cell's vector
    /// turned by `face_t` onto the side, and `cell_t` (the same turn twice)
    /// carries it to the other side. OpenFOAM's `wedge`, a `transform`
    /// condition.
    Wedge {
        face_t: [[f64; 3]; 3],
        cell_t: [[f64; 3]; 3],
    },
    /// `slip` or `symmetry` on faces at any angle: the face takes the cell's
    /// vector without its part along the face's unit normal. OpenFOAM's
    /// `basicSymmetry`, a `transform` condition.
    Slip {
        normals: Vec<Vec3>,
    },
}

impl VectorBc {
    /// OpenFOAM's `snGradTransformDiag` for a wedge: the part of the cell
    /// value the transformed face value takes from the cell's own component,
    /// `0.5 (I − cellT)` on the diagonal.
    fn wedge_mask(cell_t: &[[f64; 3]; 3]) -> Vec3 {
        let [[xx, ..], [_, yy, _], [.., zz]] = *cell_t;
        Vec3::new(0.5 * (1.0 - xx), 0.5 * (1.0 - yy), 0.5 * (1.0 - zz))
    }

    /// A slip face's value: the cell value without its normal part.
    pub(crate) fn slip_face(normals: &[Vec3], i: usize, inside: Vec3) -> Vec3 {
        let n = normals.get(i).copied().unwrap_or_default();
        inside - n * n.dot(inside)
    }

    /// The part of each component a slip face takes implicitly, `n_i²`.
    fn slip_mask(normals: &[Vec3], i: usize) -> Vec3 {
        let n = normals.get(i).copied().unwrap_or_default();
        Vec3::new(n.x * n.x, n.y * n.y, n.z * n.z)
    }

    /// A slip face's surface-normal gradient, `−n (n·ψ) δ`.
    pub(crate) fn slip_sn_grad(normals: &[Vec3], i: usize, inside: Vec3, delta: f64) -> Vec3 {
        (Self::slip_face(normals, i, inside) - inside) * delta
    }

    /// A wedge's value on its face, from the cell value.
    fn wedge_face(face_t: &[[f64; 3]; 3], inside: Vec3) -> Vec3 {
        transform(face_t, inside)
    }

    /// A wedge's surface-normal gradient, `(cellT·ψ − ψ)·0.5·δ`.
    pub fn wedge_sn_grad(cell_t: &[[f64; 3]; 3], inside: Vec3, delta: f64) -> Vec3 {
        (transform(cell_t, inside) - inside) * (0.5 * delta)
    }
}

/// OpenFOAM's `slip`, `symmetry` and `symmetryPlane`: the normal component of the velocity is
/// zero on the face and the tangential ones have no gradient. On faces normal to an axis that is
/// a `directionMixed` with the normal axis fixed at zero; on any other face it is [`VectorBc::Slip`].
fn slip_condition(areas: &[Vec3], patch: &Patch) -> Result<VectorBc> {
    let mut normals = Vec::with_capacity(patch.size);
    for f in patch.faces() {
        let a = areas.get(f).copied().unwrap_or_default();
        let len = a.norm();
        if len <= 0.0 || !len.is_finite() {
            return Err(FvError::Condition(format!(
                "patch '{}' has a face with no area",
                patch.name
            )));
        }
        normals.push(a * (1.0 / len));
    }
    let axis = |c: f64| if c.abs() > 1.0 - 1.0e-6 { 1.0 } else { 0.0 };
    let mask: Vec<Vec3> = normals
        .iter()
        .map(|n| Vec3::new(axis(n.x), axis(n.y), axis(n.z)))
        .collect();
    if mask.iter().all(|m| m.x + m.y + m.z == 1.0) {
        return Ok(VectorBc::Mixed {
            ref_value: vec![Vec3::default(); mask.len()],
            mask,
        });
    }
    Ok(VectorBc::Slip { normals })
}

/// One vector condition per mesh patch, in patch order.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorBoundary {
    pub conditions: Vec<VectorBc>,
    /// Per patch: the solver sets the value from the flow, so that a
    /// correction of the velocity may still move it (OpenFOAM's
    /// `assignable`, as `pressureInletVelocity` answers it).
    pub assignable: Vec<bool>,
    /// The patches whose wall turns by itself, and how.
    pub turning: Vec<(usize, Turn)>,
}

impl VectorBoundary {
    pub fn from_field(field: &VectorField, mesh: &PolyMesh) -> Result<Self> {
        Self::from_field_with(field, mesh, &[])
    }

    /// As [`from_field`](Self::from_field), also taking the conditions named
    /// in `driven`, whose values the solver sets from the flow:
    /// `pressureInletVelocity` starts as its file's `value` and
    /// `pressureInletOutletVelocity` as a zero gradient.
    pub fn from_field_with(field: &VectorField, mesh: &PolyMesh, driven: &[&str]) -> Result<Self> {
        check_solvable(field)?;
        field.check_against(mesh)?;
        let mut conditions = Vec::with_capacity(mesh.patches().len());
        let mut assignable = Vec::with_capacity(mesh.patches().len());
        let mut turning = Vec::new();
        let mut areas: Option<Vec<Vec3>> = None;
        for (i, patch) in mesh.patches().iter().enumerate() {
            let pf = field.patch_field(patch).ok_or_else(|| {
                FvError::Condition(format!("no condition for patch '{}'", patch.name))
            })?;
            let given = || {
                pf.value
                    .as_ref()
                    .and_then(|d: &Data<Vec3>| d.expand(patch.size))
                    .ok_or_else(|| {
                        FvError::Condition(format!(
                            "patch '{}': {} needs a 'value' of {} items",
                            patch.name, pf.kind, patch.size
                        ))
                    })
            };
            // A wedge side takes the wedge condition and nothing else does:
            // OpenFOAM refuses the mismatch, and a zero gradient on a side
            // would drop the rotation from every term.
            if (patch.kind == PatchKind::Wedge) != (pf.kind == "wedge") {
                return Err(FvError::Condition(format!(
                    "patch '{}' is a {} patch but the field says {}",
                    patch.name,
                    patch.kind.name(),
                    pf.kind
                )));
            }
            if crate::bc::is_periodic(patch, &pf.kind)? {
                assignable.push(false);
                conditions.push(VectorBc::ZeroGradient);
                continue;
            }
            let bc = match pf.kind.as_str() {
                "fixedValue" => VectorBc::FixedValue(given()?),
                // The solver that moves the mesh says how fast.
                "noSlip" | MOVING_WALL => VectorBc::FixedValue(vec![Vec3::default(); patch.size]),
                TURNING_WALL => {
                    let Some(turn) = Turn::of_wall(pf)?.filter(|_| patch.kind == PatchKind::Wall)
                    else {
                        return Err(FvError::Condition(format!(
                            "patch '{}': only a wall can have a {TURNING_WALL}",
                            patch.name
                        )));
                    };
                    let geo = MeshGeometry::compute(mesh);
                    turning.push((i, turn));
                    let faces = geo.face_centres.iter().zip(&geo.face_areas);
                    let faces = faces.skip(patch.start).take(patch.size);
                    VectorBc::FixedValue(faces.map(|(&c, &a)| turn.along(c, a)).collect())
                }
                "zeroGradient" => VectorBc::ZeroGradient,
                "empty" => VectorBc::Empty,
                "wedge" => {
                    let areas = areas.get_or_insert_with(|| MeshGeometry::compute(mesh).face_areas);
                    let face_t = wedge_face_rotation(areas, patch);
                    VectorBc::Wedge {
                        face_t,
                        cell_t: mat_mul(&face_t, &face_t),
                    }
                }
                "slip" | "symmetry" | "symmetryPlane" => {
                    let areas = areas.get_or_insert_with(|| MeshGeometry::compute(mesh).face_areas);
                    slip_condition(areas, patch)?
                }
                "pressureInletVelocity" if driven.contains(&"pressureInletVelocity") => {
                    VectorBc::FixedValue(given()?)
                }
                "codedFixedValue" if driven.contains(&"codedFixedValue") => {
                    VectorBc::FixedValue(given()?)
                }
                // Held at the stream's value until the solver weighs it.
                "freestreamVelocity" if driven.contains(&"freestreamVelocity") => {
                    let ref_value = pf
                        .settings
                        .values("freestreamValue")
                        .map(|v| Data::<Vec3>::parse(v, "freestreamValue"))
                        .transpose()?
                        .and_then(|d| d.expand(patch.size))
                        .ok_or_else(|| {
                            FvError::Condition(format!(
                                "patch '{}': freestreamVelocity needs a 'freestreamValue' of {} items",
                                patch.name, patch.size
                            ))
                        })?;
                    VectorBc::Mixed {
                        mask: vec![Vec3::new(1.0, 1.0, 1.0); patch.size],
                        ref_value,
                    }
                }
                "pressureInletOutletVelocity"
                    if driven.contains(&"pressureInletOutletVelocity") =>
                {
                    if pf.settings.values("tangentialVelocity").is_some() {
                        return Err(FvError::Condition(format!(
                            "patch '{}': a tangentialVelocity is not supported yet",
                            patch.name
                        )));
                    }
                    VectorBc::Mixed {
                        mask: vec![Vec3::default(); patch.size],
                        ref_value: vec![Vec3::default(); patch.size],
                    }
                }
                other => {
                    return Err(FvError::Condition(format!(
                        "patch '{}': '{other}' is not supported for vectors yet",
                        patch.name
                    )));
                }
            };
            if (patch.kind == PatchKind::Empty) != (bc == VectorBc::Empty) {
                return Err(FvError::Condition(format!(
                    "patch '{}' is a {} patch but the field says {}",
                    patch.name,
                    patch.kind.name(),
                    pf.kind
                )));
            }
            assignable.push(driven.contains(&pf.kind.as_str()));
            conditions.push(bc);
        }
        Ok(Self {
            conditions,
            assignable,
            turning,
        })
    }

    /// How the wall of patch `i` turns, when it does by itself.
    pub fn turn(&self, i: usize) -> Option<Turn> {
        self.turning.iter().find(|(p, _)| *p == i).map(|(_, t)| *t)
    }

    /// Whether the condition on patch `i` sets the value (OpenFOAM's
    /// `fixesValue`, and the opposite of `assignable`).
    pub fn fixes_value(&self, i: usize) -> bool {
        matches!(self.conditions.get(i), Some(VectorBc::FixedValue(_)))
            && !self.assignable.get(i).copied().unwrap_or(false)
    }

    /// The unit normal (up to its sign) of face `k` of patch `i` when the
    /// flow slips along it: only the velocity across the face is fixed, at
    /// zero.
    pub(crate) fn slip_normal(&self, i: usize, k: usize) -> Option<Vec3> {
        match self.conditions.get(i)? {
            VectorBc::Slip { normals } => normals.get(k).copied(),
            // `slip_condition`'s form for a face across an axis. The one
            // `pressureInletOutletVelocity` takes fixes two components or
            // none.
            VectorBc::Mixed { mask, .. } => mask.get(k).copied().filter(|m| m.x + m.y + m.z == 1.0),
            _ => None,
        }
    }

    /// The value on every boundary face given the cell values, `None` on
    /// empty patches.
    pub fn face_values(&self, mesh: &PolyMesh, cells: &[Vec3]) -> Vec<Option<Vec3>> {
        par::edges(mesh, |e| {
            let i = e.i;
            let inside = cells.get(e.cell).copied().unwrap_or_default();
            match self.conditions.get(e.patch)? {
                VectorBc::FixedValue(v) => v.get(i).copied(),
                VectorBc::ZeroGradient => Some(inside),
                VectorBc::Empty => None,
                VectorBc::Wedge { face_t, .. } => Some(VectorBc::wedge_face(face_t, inside)),
                VectorBc::Slip { normals } => Some(VectorBc::slip_face(normals, i, inside)),
                VectorBc::Mixed { mask, ref_value } => {
                    let m = mask.get(i).copied().unwrap_or_default();
                    let r = ref_value.get(i).copied().unwrap_or_default();
                    Some(Vec3::new(
                        m.x * r.x + (1.0 - m.x) * inside.x,
                        m.y * r.y + (1.0 - m.y) * inside.y,
                        m.z * r.z + (1.0 - m.z) * inside.z,
                    ))
                }
            }
        })
    }
}

/// Which components are solved for: all but the directions normal to the
/// mesh's empty patches (OpenFOAM's `solutionD`).
pub fn solution_directions(mesh: &PolyMesh, fv: &FvGeometry) -> [bool; 3] {
    let mut empty = Vec3::default();
    let mut n_empty = 0usize;
    for patch in mesh.patches() {
        if patch.kind != PatchKind::Empty {
            continue;
        }
        for f in patch.faces() {
            let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
            empty = empty + Vec3::new(s.x.abs(), s.y.abs(), s.z.abs());
            n_empty += 1;
        }
    }
    if n_empty == 0 {
        return [true; 3];
    }
    let mag = empty.norm();
    if mag > 0.0 {
        empty = empty / mag;
    }
    [empty.x <= 1e-6, empty.y <= 1e-6, empty.z <= 1e-6]
}

fn cmpt_av(v: Vec3) -> f64 {
    (v.x + v.y + v.z) / 3.0
}

fn mul_cmpt(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

/// An equation in a vector field: `A ψ − source` with per-component
/// boundary coefficients, one entry per boundary face.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorMatrix {
    pub ldu: LduMatrix,
    pub source: Vec<Vec3>,
    /// Added to the diagonal of each component (`internalCoeffs`).
    pub internal_coeffs: Vec<Vec3>,
    /// Added to the source (`boundaryCoeffs`).
    pub boundary_coeffs: Vec<Vec3>,
}

impl VectorMatrix {
    /// An all-zero equation on `mesh`.
    pub fn new(mesh: &PolyMesh) -> Self {
        let nb = mesh.addressing().edges();
        Self {
            ldu: LduMatrix::new(mesh),
            source: par::blank(mesh.n_cells()),
            internal_coeffs: vec![Vec3::default(); nb],
            boundary_coeffs: vec![Vec3::default(); nb],
        }
    }

    fn combine(&mut self, other: &Self, sign: f64) {
        let add = |a: &mut [f64], b: &[f64]| {
            par::each(a, |i, x| {
                let y = b.get(i).copied().unwrap_or(0.0);
                *x = if sign > 0.0 { *x + y } else { *x - y };
            });
        };
        let add3 = |a: &mut [Vec3], b: &[Vec3]| {
            par::each(a, |i, x| {
                let y = b.get(i).copied().unwrap_or_default();
                *x = if sign > 0.0 { *x + y } else { *x - y };
            });
        };
        add(&mut self.ldu.diag, &other.ldu.diag);
        add(&mut self.ldu.upper, &other.ldu.upper);
        add(&mut self.ldu.lower, &other.ldu.lower);
        add3(&mut self.source, &other.source);
        add3(&mut self.internal_coeffs, &other.internal_coeffs);
        add3(&mut self.boundary_coeffs, &other.boundary_coeffs);
    }

    /// Implicit under-relaxation by `alpha`, as `fvMatrix::relax`: the
    /// diagonal is first made at least as large as the off-diagonals (the
    /// boundary counted at its largest component), divided by `alpha`, and
    /// what it gained is balanced in the source with `psi`.
    pub fn relax(&mut self, mesh: &PolyMesh, psi: &[Vec3], alpha: f64) {
        if alpha <= 0.0 {
            return;
        }
        let d0 = self.ldu.diag.clone();
        let sum_off = self.ldu.sum_mag_off_diagonal();
        let ic = |k: usize| self.internal_coeffs.get(k).copied().unwrap_or_default();
        let cells = mesh.addressing();
        par::scatter_edges(cells, &mut self.ldu.diag, |d, k| {
            let ic = ic(k);
            *d += ic.x.abs().max(ic.y.abs()).max(ic.z.abs());
        });
        par::each(&mut self.ldu.diag, |c, d| {
            *d = d.abs().max(sum_off.get(c).copied().unwrap_or(0.0));
            *d /= alpha;
        });
        par::scatter_edges(cells, &mut self.ldu.diag, |d, k| {
            let ic = ic(k);
            *d -= ic.x.min(ic.y).min(ic.z);
        });
        let diag = &self.ldu.diag;
        par::each(&mut self.source, |c, s| {
            if let (Some(&d), Some(&d0), Some(&p)) = (diag.get(c), d0.get(c), psi.get(c)) {
                *s = *s + p * (d - d0);
            }
        });
    }

    /// `self + other`, term by term.
    pub fn add(&mut self, other: &Self) {
        self.combine(other, 1.0);
    }

    /// `self − other`, term by term.
    pub fn sub(&mut self, other: &Self) {
        self.combine(other, -1.0);
    }

    /// Implicit Euler `∂ψ/∂t`.
    pub fn ddt_euler(mesh: &PolyMesh, fv: &FvGeometry, old: &[Vec3], dt: f64) -> Result<Self> {
        if !(dt > 0.0 && dt.is_finite()) {
            return Err(FvError::Setup(format!("time step {dt} is not positive")));
        }
        let r_dt = 1.0 / dt;
        let mut m = Self::new(mesh);
        par::each2(&mut m.ldu.diag, &mut m.source, |c, d, s| {
            if let (Some(&v), Some(&o)) = (fv.volumes().get(c), old.get(c)) {
                *d = r_dt * v;
                *s = o * r_dt * v;
            }
        });
        Ok(m)
    }

    /// Implicit `∂ψ/∂t = new ψ − known`, `known` in each cell from
    /// [`crate::TimeCoeffs::known`].
    pub fn ddt(mesh: &PolyMesh, fv: &FvGeometry, new: f64, known: &[Vec3]) -> Self {
        let mut m = Self::new(mesh);
        par::each2(&mut m.ldu.diag, &mut m.source, |c, d, s| {
            if let (Some(&v), Some(&k)) = (fv.volumes().get(c), known.get(c)) {
                *d = new * v;
                *s = k * v;
            }
        });
        m
    }

    /// Implicit `∇·(φ ψ)` for the face flux `phi` (every face). `psi` is the
    /// field's cell values, which a wedge's explicit part reads.
    pub fn convection(
        mesh: &PolyMesh,
        fv: &FvGeometry,
        bc: &VectorBoundary,
        phi: &[f64],
        psi: &[Vec3],
        scheme: Interpolation,
    ) -> Result<Self> {
        let mut m = Self::new(mesh);
        crate::ops::convection_interior(&mut m.ldu, mesh, fv, phi, scheme)?;
        let inside = |c: usize| psi.get(c).copied().unwrap_or_default();
        let ones = Vec3::new(1.0, 1.0, 1.0);
        par::set_edges(mesh, &mut m.internal_coeffs, &mut m.boundary_coeffs, |e| {
            let i = e.i;
            let flux = phi.get(e.face).copied().unwrap_or(0.0);
            let (internal, boundary) = match bc.conditions.get(e.patch)? {
                VectorBc::FixedValue(v) => (Vec3::default(), v.get(i).copied()?),
                VectorBc::ZeroGradient => (ones, Vec3::default()),
                VectorBc::Mixed { mask, ref_value } => {
                    let m = mask.get(i).copied().unwrap_or_default();
                    let r = ref_value.get(i).copied().unwrap_or_default();
                    (ones - m, mul_cmpt(m, r))
                }
                VectorBc::Wedge { face_t, cell_t } => {
                    let pif = inside(e.cell);
                    let internal = ones - VectorBc::wedge_mask(cell_t);
                    let face = VectorBc::wedge_face(face_t, pif);
                    (internal, face - mul_cmpt(internal, pif))
                }
                VectorBc::Slip { normals } => {
                    let pif = inside(e.cell);
                    let internal = ones - VectorBc::slip_mask(normals, i);
                    let face = VectorBc::slip_face(normals, i, pif);
                    (internal, face - mul_cmpt(internal, pif))
                }
                VectorBc::Empty => return None,
            };
            Some((internal * flux, boundary * -flux))
        });
        Ok(m)
    }

    /// Implicit `∇·(Γ∇ψ)` with `gamma` given on every face, OpenFOAM's sign
    /// (negative diagonal). Non-orthogonal correction is not supported here.
    pub fn laplacian(
        mesh: &PolyMesh,
        fv: &FvGeometry,
        bc: &VectorBoundary,
        gamma: &[f64],
        psi: &[Vec3],
        sn_grad: SnGrad,
    ) -> Result<Self> {
        let gamma = |f: usize| gamma.get(f).copied().unwrap_or(0.0);
        if sn_grad == SnGrad::Corrected {
            return Err(FvError::Setup(
                "the corrected Laplacian of a vector is not supported yet".into(),
            ));
        }
        let dc = sn_grad.coeffs(fv);
        let mut m = Self::new(mesh);
        let gm = |f: usize| gamma(f) * fv.mag_sf.get(f).copied().unwrap_or(0.0);
        couple(&mut m.ldu, |f| dc.get(f).copied().unwrap_or(0.0) * gm(f));
        let inside = |c: usize| psi.get(c).copied().unwrap_or_default();
        par::set_edges(mesh, &mut m.internal_coeffs, &mut m.boundary_coeffs, |e| {
            let (i, f) = (e.i, e.face);
            let gm = gm(f);
            let d = dc.get(f).copied().unwrap_or(0.0);
            let straight = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
            Some(match bc.conditions.get(e.patch)? {
                VectorBc::FixedValue(v) => {
                    let value = v.get(i).copied().unwrap_or_default();
                    let g = -d;
                    (Vec3::new(gm * g, gm * g, gm * g), (value * d) * -gm)
                }
                VectorBc::Mixed { mask, ref_value } => {
                    let mk = mask.get(i).copied().unwrap_or_default();
                    let r = ref_value.get(i).copied().unwrap_or_default();
                    (mk * (-d * gm), mul_cmpt(mk, r) * (-d * gm))
                }
                VectorBc::Wedge { cell_t, .. } => {
                    let pif = inside(e.cell);
                    let internal = VectorBc::wedge_mask(cell_t) * -straight;
                    let sn = VectorBc::wedge_sn_grad(cell_t, pif, straight);
                    (internal * gm, (sn - mul_cmpt(internal, pif)) * -gm)
                }
                VectorBc::Slip { normals } => {
                    let pif = inside(e.cell);
                    let internal = VectorBc::slip_mask(normals, i) * -straight;
                    let sn = VectorBc::slip_sn_grad(normals, i, pif, straight);
                    (internal * gm, (sn - mul_cmpt(internal, pif)) * -gm)
                }
                VectorBc::ZeroGradient | VectorBc::Empty => return None,
            })
        });
        Ok(m)
    }

    /// The boundary's coefficients on the face `k` of the boundary.
    fn internal(&self, k: usize) -> Vec3 {
        self.internal_coeffs.get(k).copied().unwrap_or_default()
    }

    fn boundary(&self, k: usize) -> Vec3 {
        self.boundary_coeffs.get(k).copied().unwrap_or_default()
    }

    /// The diagonal with the mean of the boundary coefficients (OpenFOAM's `D()`).
    pub fn d(&self, mesh: &PolyMesh) -> Vec<f64> {
        let mut d = self.ldu.diag.clone();
        par::scatter_edges(mesh.addressing(), &mut d, |d, k| {
            *d += cmpt_av(self.internal(k));
        });
        d
    }

    /// `A`: the diagonal per unit volume.
    pub fn a(&self, mesh: &PolyMesh, fv: &FvGeometry) -> Vec<f64> {
        let mut a = self.d(mesh);
        par::each(&mut a, |c, a| {
            *a /= fv.volumes().get(c).copied().unwrap_or(1.0)
        });
        a
    }

    /// `H(1)`: minus the off-diagonal coefficients summed per row, per unit
    /// volume (`fvMatrix::H1`), what SIMPLEC takes from `A`.
    pub fn h1(&self, fv: &FvGeometry) -> Vec<f64> {
        let ldu = &self.ldu;
        let at = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
        let mut h1 = vec![0.0; ldu.n_cells()];
        par::scatter(
            &ldu.cells,
            &mut h1,
            leave,
            |f, _, _| (at(&ldu.upper, f), at(&ldu.lower, f)),
            |x, &(up, lo), side| match side {
                Side::Owner => *x -= up,
                Side::Neighbour => *x -= lo,
            },
            no_edges(),
            |c, x| *x /= fv.volumes().get(c).copied().unwrap_or(1.0),
        );
        h1
    }

    /// `H`: everything but the diagonal, applied to `psi`, per unit volume.
    /// Components outside `valid` are zero.
    pub fn h(&self, mesh: &PolyMesh, fv: &FvGeometry, psi: &[Vec3], valid: [bool; 3]) -> Vec<Vec3> {
        let n = psi.len();
        let cells = mesh.addressing();
        let mut h: Vec<Vec3> = par::blank(n);
        // The boundary's part of the diagonal that `A` does not hold: the
        // mean of the components less each one.
        par::scatter_edges(cells, &mut h, |x, k| *x = *x + self.internal(k));
        par::each(&mut h, |_, x| *x = *x * -1.0);
        par::scatter_edges(cells, &mut h, |x, k| {
            let a = cmpt_av(self.internal(k));
            *x = *x + Vec3::new(a, a, a);
        });

        let ldu = &self.ldu;
        let mut off: Vec<Vec3> = par::blank(n);
        par::scatter(
            &ldu.cells,
            &mut off,
            leave,
            |f, l, u| {
                let (Some(&pl), Some(&pu), Some(&up), Some(&lo)) =
                    (psi.get(l), psi.get(u), ldu.upper.get(f), ldu.lower.get(f))
                else {
                    return (Vec3::default(), Vec3::default());
                };
                (fv.seen(f, pu) * up, fv.back(f, pl) * lo)
            },
            |x, &(up, lo), side| match side {
                Side::Owner => *x = *x - up,
                Side::Neighbour => *x = *x - lo,
            },
            no_edges(),
            leave,
        );
        par::each(&mut h, |c, x| {
            if let (Some(&p), Some(&o), Some(&s)) = (psi.get(c), off.get(c), self.source.get(c)) {
                *x = mul_cmpt(*x, p) + (o + s);
            }
        });
        par::scatter_edges(cells, &mut h, |x, k| *x = *x + self.boundary(k));
        par::each(&mut h, |c, x| {
            *x = *x / fv.volumes().get(c).copied().unwrap_or(1.0);
            for (k, ok) in valid.iter().enumerate() {
                if !ok {
                    x[k] = 0.0;
                }
            }
        });
        h
    }

    /// Solves each valid component in turn, as OpenFOAM's `solveSegregated`:
    /// `extra` (already times the cell volume) is added to the source first.
    /// `solve` is called with the component's matrix, its unknowns and the
    /// component index.
    pub fn solve_segregated<E: From<FvError>>(
        &self,
        mesh: &PolyMesh,
        psi: &mut [Vec3],
        extra: Option<&[Vec3]>,
        valid: [bool; 3],
        mut solve: impl FnMut(&LduMatrix, &mut [f64], usize) -> std::result::Result<Performance, E>,
    ) -> std::result::Result<Vec<(usize, Performance)>, E> {
        let mut done = self.each_component(mesh, psi, extra, valid, &mut solve)?;
        if turned_faces(mesh).next().is_none() {
            return Ok(done);
        }
        // Across sides that turn into each other a component depends on the others, which are
        // held as they were: solved again until what that left is small.
        for _ in 1..TURNED_SWEEPS {
            let again = self.each_component(mesh, psi, extra, valid, &mut solve)?;
            let mut settled = true;
            for ((_, first), (_, next)) in done.iter_mut().zip(&again) {
                settled &= next.initial_residual <= TURNED_LEFT * first.initial_residual;
                first.final_residual = next.final_residual;
                first.iterations += next.iterations;
                first.converged = next.converged;
            }
            if settled {
                break;
            }
        }
        Ok(done)
    }

    /// What `psi` leaves of each cell's equation, `source − A ψ` with the boundaries counted;
    /// zero in the directions that are not solved.
    pub fn residual(&self, mesh: &PolyMesh, psi: &[Vec3], valid: [bool; 3]) -> Result<Vec<Vec3>> {
        let mut out: Vec<Vec3> = par::blank(psi.len());
        let mut x = psi.to_vec();
        self.each_component(mesh, &mut x, None, valid, |m, x, cmpt| {
            let r = m.residual(x);
            par::each(&mut out, |c, o| o[cmpt] = r.get(c).copied().unwrap_or(0.0));
            Ok::<_, FvError>(())
        })?;
        Ok(out)
    }

    /// Hands `each` the scalar equation of every valid component, with its boundaries in it.
    fn each_component<R, E: From<FvError>>(
        &self,
        mesh: &PolyMesh,
        psi: &mut [Vec3],
        extra: Option<&[Vec3]>,
        valid: [bool; 3],
        mut each: impl FnMut(&LduMatrix, &mut [f64], usize) -> std::result::Result<R, E>,
    ) -> std::result::Result<Vec<(usize, R)>, E> {
        if psi.len() != self.source.len() {
            return Err(FvError::Shape(format!(
                "{} unknowns for {} rows",
                psi.len(),
                self.source.len()
            ))
            .into());
        }
        let mut source = self.source.clone();
        if let Some(extra) = extra {
            par::each(&mut source, |c, s| {
                *s = *s + extra.get(c).copied().unwrap_or_default();
            });
        }
        let cells = mesh.addressing();
        par::scatter_edges(cells, &mut source, |x, k| *x = *x + self.boundary(k));
        let mut out = Vec::new();
        let mut m = self.ldu.clone();
        // What is across a turn goes to the source, as it stands.
        let turned: Vec<_> = turned_faces(mesh).collect();
        for &(f, _) in &turned {
            for v in [&mut m.upper, &mut m.lower] {
                if let Some(x) = v.get_mut(f) {
                    *x = 0.0;
                }
            }
        }
        for (cmpt, ok) in valid.iter().enumerate() {
            if !ok {
                continue;
            }
            m.diag.clone_from(&self.ldu.diag);
            par::scatter_edges(cells, &mut m.diag, |x, k| *x += self.internal(k)[cmpt]);
            par::each(&mut m.source, |c, s| {
                *s = source.get(c).map_or(0.0, |s| s[cmpt]);
            });
            for (f, turn) in &turned {
                let (Some(&o), Some(&n)) = (mesh.owner().get(*f), mesh.neighbour().get(*f)) else {
                    continue;
                };
                let held = |c: usize| psi.get(c).copied().unwrap_or_default();
                let of = |v: &[f64]| v.get(*f).copied().unwrap_or(0.0);
                let seen = transform(turn, held(n));
                let back = transform(&transpose(turn), held(o));
                if let Some(s) = m.source.get_mut(o) {
                    *s -= of(&self.ldu.upper) * seen[cmpt];
                }
                if let Some(s) = m.source.get_mut(n) {
                    *s -= of(&self.ldu.lower) * back[cmpt];
                }
            }
            let mut x = par::map(psi.len(), |c| psi.get(c).map_or(0.0, |p| p[cmpt]));
            let result = each(&m, &mut x, cmpt)?;
            par::each(psi, |c, p| p[cmpt] = x.get(c).copied().unwrap_or(0.0));
            out.push((cmpt, result));
        }
        Ok(out)
    }
}

/// `Sf & ψ_f` on every face, with `ψ_f = w·(P − N) + N` inside and the
/// boundary values given (zero on empty faces): OpenFOAM's `dotInterpolate`.
pub fn dot_interpolate(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[Vec3],
    boundary: &[Option<Vec3>],
) -> Vec<f64> {
    let sf = &fv.geo.face_areas;
    let n_internal = mesh.n_internal_faces();
    let area = |f: usize| sf.get(f).copied().unwrap_or_default();
    par::faces(
        mesh,
        |f, o, n| {
            let w = fv.weights.get(f).copied().unwrap_or(0.5);
            let (Some(&o), Some(&n)) = (cells.get(o), cells.get(n)) else {
                return 0.0;
            };
            let n = fv.seen(f, n);
            area(f).dot((o - n) * w + n)
        },
        |e| match boundary.get(e.face - n_internal) {
            Some(Some(v)) => area(e.face).dot(*v),
            _ => 0.0,
        },
    )
}

/// How a vector is taken to the faces for its flux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FaceScheme {
    /// `linear`: the value where the line between the cells crosses the face.
    #[default]
    Linear,
    /// `skewCorrected linear`: the value at the centre of the face.
    SkewCorrected,
}

/// [`dot_interpolate`] under a scheme.
pub fn dot_interpolate_with(
    scheme: FaceScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[Vec3],
    boundary: &[Option<Vec3>],
) -> Vec<f64> {
    let mut out = dot_interpolate(mesh, fv, cells, boundary);
    if scheme == FaceScheme::SkewCorrected {
        let mut g = gauss_grad_vector(mesh, fv, cells, boundary);
        correct_skewness(mesh, fv, &mut g);
        let moved = skew_correction(mesh, fv, &g);
        par::each(&mut out, |f, x| {
            if let (Some(s), Some(&v)) = (fv.geo.face_areas.get(f), moved.get(f)) {
                *x += s.dot(v);
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slip wall at an angle to the axes: its face keeps the tangential part
    /// of the cell's velocity, and the matrices hold that same value and
    /// gradient.
    #[test]
    fn a_slanted_slip_face_drops_only_the_normal_part() {
        let n = Vec3::new(-0.6, 0.8, 0.0);
        let normals = [n];
        let inside = Vec3::new(10.0, 2.0, 1.0);
        let face = VectorBc::slip_face(&normals, 0, inside);
        assert!(n.dot(face).abs() < 1e-12);
        let tangent = Vec3::new(0.8, 0.6, 0.0);
        assert!((tangent.dot(face) - tangent.dot(inside)).abs() < 1e-12);
        assert!((face.z - inside.z).abs() < 1e-12);
        let sn = VectorBc::slip_sn_grad(&normals, 0, inside, 4.0);
        assert!((sn - (face - inside) * 4.0).norm() < 1e-12);
    }

    /// The nozzle's wedge mesh, and a boundary giving its two sides the
    /// wedge condition and everything else a zero gradient.
    fn wedge_case() -> (PolyMesh, FvGeometry, VectorBoundary) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/nozzle-practice-2026");
        let mesh = PolyMesh::read_case(dir).unwrap();
        let fv = FvGeometry::new(&mesh);
        let areas = &fv.geo.face_areas;
        let conditions = mesh
            .patches()
            .iter()
            .map(|p| match p.kind {
                PatchKind::Wedge => {
                    let face_t = wedge_face_rotation(areas, p);
                    VectorBc::Wedge {
                        face_t,
                        cell_t: mat_mul(&face_t, &face_t),
                    }
                }
                PatchKind::Empty => VectorBc::Empty,
                _ => VectorBc::ZeroGradient,
            })
            .collect::<Vec<_>>();
        let assignable = vec![false; conditions.len()];
        (
            mesh,
            fv,
            VectorBoundary {
                conditions,
                assignable,
                turning: Vec::new(),
            },
        )
    }

    /// A vector in the wedge's centre plane (no azimuthal part), which the
    /// side turns onto itself: it then lies in the side's plane, so it carries
    /// nothing through it.
    #[test]
    fn a_wedge_turns_a_vector_of_the_centre_plane_into_the_side() {
        let (mesh, fv, bc) = wedge_case();
        let cells = vec![Vec3::new(2.0, 3.0, 0.0); mesh.n_cells()];
        let faces = bc.face_values(&mesh, &cells);
        let n_internal = mesh.n_internal_faces();
        for name in ["front", "back"] {
            let patch = mesh.patch(name).unwrap();
            for f in patch.faces() {
                let v = faces[f - n_internal].unwrap();
                let s = fv.geo.face_areas[f];
                assert!(
                    (v.norm() - 13f64.sqrt()).abs() < 1e-12,
                    "turning keeps length"
                );
                assert!((v.x - 2.0).abs() < 1e-12, "{name}: {v:?}");
                // The case file has six digits per point, so its sides are flat to
                // about that.
                assert!(s.dot(v).abs() < 1e-5 * s.norm() * v.norm(), "{name}: {v:?}");
            }
        }
    }

    /// What the matrices hold for a wedge face is the face's flux and the
    /// face's gradient: `internal·ψ − boundary` recovers `φ ψ_f` and
    /// `Γ |S| ∂ψ/∂n`, as OpenFOAM's `transform` conditions give them.
    #[test]
    fn a_wedge_face_carries_its_value_and_gradient_in_the_matrices() {
        let (mesh, fv, bc) = wedge_case();
        let cells: Vec<Vec3> = (0..mesh.n_cells())
            .map(|c| Vec3::new(1.0 + c as f64 * 1e-3, 2.0 - c as f64 * 2e-3, 0.5))
            .collect();
        let phi = vec![1.0; mesh.n_faces()];
        let gamma = vec![2.0; mesh.n_faces()];
        let conv =
            VectorMatrix::convection(&mesh, &fv, &bc, &phi, &cells, Interpolation::Upwind).unwrap();
        let lap =
            VectorMatrix::laplacian(&mesh, &fv, &bc, &gamma, &cells, SnGrad::Uncorrected).unwrap();
        let faces = bc.face_values(&mesh, &cells);
        let n_internal = mesh.n_internal_faces();
        let mut seen = 0;
        for (patch, cond) in mesh.patches().iter().zip(&bc.conditions) {
            let VectorBc::Wedge { cell_t, .. } = cond else {
                continue;
            };
            for f in patch.faces() {
                let k = f - n_internal;
                let pif = cells[mesh.owner()[f]];
                let got = mul_cmpt(conv.internal_coeffs[k], pif) - conv.boundary_coeffs[k];
                let want = faces[k].unwrap();
                assert!((got - want).norm() < 1e-12, "value: {got:?} vs {want:?}");

                let dc = fv.delta_coeffs[f];
                let sn = VectorBc::wedge_sn_grad(cell_t, pif, dc);
                let got = mul_cmpt(lap.internal_coeffs[k], pif) - lap.boundary_coeffs[k];
                let want = sn * (2.0 * fv.mag_sf[f]);
                assert!((got - want).norm() < 1e-12, "gradient: {got:?} vs {want:?}");
                seen += 1;
            }
        }
        assert!(seen > 0);
    }
}
