//! Finite-volume operators on scalar fields.
//!
//! Derived from OpenFOAM's `gaussGrad`, `gaussLaplacianScheme` with the
//! `corrected` and `uncorrected` surface-normal gradients, `gaussConvectionScheme`
//! with `upwind` and `linear` interpolation, and `EulerDdtScheme`
//! (OpenFOAM, Copyright (C) 2011-2017 OpenFOAM Foundation and OpenCFD Ltd.,
//! GPL-3.0-or-later).
//!
//! Sign convention: [`diffusion`] builds `−∇·(Γ∇φ)`, the negated Laplacian,
//! so that diffusion matrices have a positive diagonal and are solved as
//! written. That is OpenFOAM's `-fvm::laplacian(Γ, φ)`.

use vortia_core::Vec3;
use vortia_mesh::PolyMesh;

use crate::bc::{Boundary, ScalarBc};
use crate::error::{FvError, Result};
use crate::fvgeom::FvGeometry;
use crate::ldu::LduMatrix;
use crate::limited::{self, GradScheme};
use crate::par::{self, Side, leave, no_edges};

/// `Gauss linear` gradient of a cell field.
pub fn grad(mesh: &PolyMesh, fv: &FvGeometry, bc: &Boundary, cells: &[f64]) -> Vec<Vec3> {
    grad_with(GradScheme::GaussLinear, mesh, fv, bc, cells)
}

/// The gradient of a cell field under a `gradSchemes` entry.
pub fn grad_with(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &Boundary,
    cells: &[f64],
) -> Vec<Vec3> {
    let boundary = bc.face_values(mesh, cells, &fv.non_orth_delta_coeffs);
    limited::grad(scheme, mesh, fv, cells, &boundary)
}

/// How the face-normal gradient treats non-orthogonal faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnGrad {
    /// The difference of the two cells over their distance, as if every
    /// face were orthogonal.
    Orthogonal,
    /// The orthogonal part only.
    Uncorrected,
    /// Plus an explicit correction from the interpolated cell gradient.
    Corrected,
}

impl SnGrad {
    /// From a `laplacianSchemes` entry such as `Gauss linear corrected`.
    pub fn from_scheme(words: &[&str]) -> Result<Self> {
        match words {
            ["Gauss", "linear", "corrected"] => Ok(Self::Corrected),
            ["Gauss", "linear", "uncorrected"] => Ok(Self::Uncorrected),
            ["Gauss", "linear", "orthogonal"] => Ok(Self::Orthogonal),
            other => Err(FvError::Setup(format!(
                "laplacian scheme '{}' is not supported yet",
                other.join(" ")
            ))),
        }
    }
}

impl SnGrad {
    /// The same without the explicit correction, which a caller that
    /// applies it itself (see [`crate::correction`]) leaves to the matrix
    /// functions.
    pub fn without_correction(self) -> Self {
        match self {
            Self::Corrected => Self::Uncorrected,
            other => other,
        }
    }

    /// The face coefficients this gradient multiplies the cell difference by.
    pub fn coeffs(self, fv: &FvGeometry) -> &[f64] {
        match self {
            Self::Orthogonal => &fv.delta_coeffs,
            Self::Uncorrected | Self::Corrected => &fv.non_orth_delta_coeffs,
        }
    }
}

/// Adds a coupling of `coeff(f)` across every internal face `f`: off the
/// diagonal with its sign, and on the diagonal of both cells against it.
pub(crate) fn couple(m: &mut LduMatrix, coeff: impl Fn(usize) -> f64 + Sync + Send) {
    par::each2(&mut m.upper, &mut m.lower, |f, up, lo| {
        let c = coeff(f);
        *up += c;
        *lo += c;
    });
    par::scatter(
        &m.cells,
        &mut m.diag,
        leave,
        |f, _, _| coeff(f),
        |d, c, _| *d -= c,
        no_edges(),
        leave,
    );
}

/// Adds `−∇·(Γ∇φ)` with constant `gamma` to `m`. `cells` is the current
/// solution, used by the explicit correction.
pub fn diffusion(
    m: &mut LduMatrix,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &Boundary,
    gamma: f64,
    sn_grad: SnGrad,
    cells: &[f64],
) -> Result<()> {
    let dc = sn_grad.coeffs(fv);
    couple(m, |f| {
        -(gamma * fv.mag_sf.get(f).copied().unwrap_or(0.0) * dc.get(f).copied().unwrap_or(0.0))
    });

    for (patch, cond) in mesh.patches().iter().zip(&bc.conditions) {
        for (i, f) in patch.faces().enumerate() {
            let Some(&c) = mesh.owner().get(f) else {
                continue;
            };
            let gm = gamma * fv.mag_sf.get(f).copied().unwrap_or(0.0);
            match cond {
                ScalarBc::FixedValue(v) => {
                    // The same coefficient as the internal faces.
                    let k = gm * dc.get(f).copied().unwrap_or(0.0);
                    if let (Some(d), Some(s)) = (m.diag.get_mut(c), m.source.get_mut(c)) {
                        *d += k;
                        *s += k * v.get(i).copied().unwrap_or(0.0);
                    }
                }
                ScalarBc::FixedGradient(g) => {
                    if let Some(s) = m.source.get_mut(c) {
                        *s += gm * g.get(i).copied().unwrap_or(0.0);
                    }
                }
                ScalarBc::ZeroGradient | ScalarBc::Reflect | ScalarBc::Empty => {}
                ScalarBc::Mixed {
                    fraction,
                    ref_value,
                    ref_gradient,
                } => {
                    let frac = fraction.get(i).copied().unwrap_or(0.0);
                    let k = gm * dc.get(f).copied().unwrap_or(0.0) * frac;
                    if let (Some(d), Some(s)) = (m.diag.get_mut(c), m.source.get_mut(c)) {
                        *d += k;
                        *s += k * ref_value.get(i).copied().unwrap_or(0.0)
                            + gm * (1.0 - frac) * ref_gradient.get(i).copied().unwrap_or(0.0);
                    }
                }
                ScalarBc::Calculated(_) => {
                    return Err(FvError::Condition(format!(
                        "patch '{}': a 'calculated' condition cannot be solved for",
                        patch.name
                    )));
                }
            }
        }
    }

    if sn_grad == SnGrad::Corrected {
        let g = grad(mesh, fv, bc, cells);
        par::scatter(
            &m.cells,
            &mut m.source,
            leave,
            |f, l, u| {
                let (Some(&w), Some(&cv), Some(&gl), Some(&gu)) =
                    (fv.weights.get(f), fv.corr_vecs.get(f), g.get(l), g.get(u))
                else {
                    return 0.0;
                };
                let gf = gl * w + fv.seen(f, gu) * (1.0 - w);
                gamma * fv.mag_sf.get(f).copied().unwrap_or(0.0) * cv.dot(gf)
            },
            // −∇·(correction flux) moved to the right-hand side.
            |s, flux, side| match side {
                Side::Owner => *s += flux,
                Side::Neighbour => *s -= flux,
            },
            no_edges(),
            leave,
        );
    }
    Ok(())
}

/// How `Gauss <scheme>` interpolates the convected value to a face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Interpolation {
    /// The value of the cell the flux comes from.
    Upwind,
    /// The distance-weighted mean of the two cells.
    Linear,
    /// `linearUpwind`: the upwind value plus the gradient (under the given
    /// scheme) carried from the upwind cell's centre to the face. Matrices
    /// take the upwind part implicitly; the correction is explicit, see
    /// [`crate::limited::linear_upwind_correction`].
    LinearUpwind(GradScheme),
}

impl Interpolation {
    /// From a `divSchemes` entry such as `Gauss upwind`. `bounded` changes
    /// the equation, not the interpolation: read it with [`Convection`].
    pub fn from_scheme(words: &[&str]) -> Result<Self> {
        Self::from_scheme_with(words, |_| None)
    }

    /// As [`from_scheme`](Self::from_scheme), also taking `linearUpwind`,
    /// whose gradient is the `gradSchemes` entry that `grad` names.
    pub fn from_scheme_with(
        words: &[&str],
        grad: impl Fn(&str) -> Option<Result<GradScheme>>,
    ) -> Result<Self> {
        match words {
            ["Gauss", "upwind"] => Ok(Self::Upwind),
            ["Gauss", "linear"] => Ok(Self::Linear),
            ["Gauss", "linearUpwind", name] => match grad(name) {
                Some(g) => Ok(Self::LinearUpwind(g?)),
                None => Err(FvError::Setup(format!(
                    "div scheme '{}' is not supported yet",
                    words.join(" ")
                ))),
            },
            other => Err(FvError::Setup(format!(
                "div scheme '{}' is not supported yet",
                other.join(" ")
            ))),
        }
    }

    /// The gradient `linearUpwind` reads, if this is that scheme.
    pub fn grad_scheme(self) -> Option<GradScheme> {
        match self {
            Self::LinearUpwind(g) => Some(g),
            _ => None,
        }
    }

    /// The weight of the owner's value on a face with flux `flux`.
    pub fn weight(self, fv: &FvGeometry, face: usize, flux: f64) -> f64 {
        match self {
            Self::Upwind | Self::LinearUpwind(_) => {
                if flux >= 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Linear => fv.weights.get(face).copied().unwrap_or(0.5),
        }
    }
}

/// A `divSchemes` entry: the interpolation, and whether it is `bounded`,
/// which takes `(∇·φ) ψ` back out so that a flux that does not conserve
/// (a steady solve before it converges) cannot change a uniform field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Convection {
    pub interpolation: Interpolation,
    pub bounded: bool,
}

impl Convection {
    /// From a `divSchemes` entry such as `bounded Gauss linear`.
    pub fn from_scheme(words: &[&str]) -> Result<Self> {
        Self::from_scheme_with(words, |_| None)
    }

    /// As [`from_scheme`](Self::from_scheme), with `grad` resolving the
    /// gradient a `linearUpwind` entry names.
    pub fn from_scheme_with(
        words: &[&str],
        grad: impl Fn(&str) -> Option<Result<GradScheme>>,
    ) -> Result<Self> {
        let (bounded, rest) = match words {
            ["bounded", rest @ ..] => (true, rest),
            all => (false, all),
        };
        Ok(Self {
            interpolation: Interpolation::from_scheme_with(rest, grad)?,
            bounded,
        })
    }
}

/// What `bounded` subtracts, `fvm::Sp(fvc::surfaceIntegrate(phi), ψ)`: the
/// cell's net outflow on the diagonal.
pub fn bounded_correction(m: &mut LduMatrix, mesh: &PolyMesh, fv: &FvGeometry, phi: &[f64]) {
    let div = surface_integrate(mesh, fv, phi);
    for ((d, &net), &v) in m.diag.iter_mut().zip(&div).zip(fv.volumes()) {
        *d -= v * net;
    }
}

/// The internal-face part of the implicit `∇·(φ ψ)`, shared by every
/// matrix type: it checks that `phi` has one flux per face.
pub(crate) fn convection_interior(
    m: &mut LduMatrix,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    phi: &[f64],
    scheme: Interpolation,
) -> Result<()> {
    if phi.len() != mesh.n_faces() {
        return Err(FvError::Shape(format!(
            "{} face fluxes for {} faces",
            phi.len(),
            mesh.n_faces()
        )));
    }
    // The owner's share goes on the diagonal, the neighbour's off it;
    // OpenFOAM's `negSumDiag` makes each row sum to the net outflow.
    let coeffs = |f: usize| {
        let flux = phi.get(f).copied().unwrap_or(0.0);
        let lower = -scheme.weight(fv, f, flux) * flux;
        (lower, lower + flux)
    };
    par::each2(&mut m.upper, &mut m.lower, |f, up, lo| {
        let (lower, upper) = coeffs(f);
        *up += upper;
        *lo += lower;
    });
    par::scatter(
        &m.cells,
        &mut m.diag,
        leave,
        |f, _, _| coeffs(f),
        |d, (lower, upper), side| match side {
            Side::Owner => *d -= lower,
            Side::Neighbour => *d -= upper,
        },
        no_edges(),
        leave,
    );
    Ok(())
}

/// Adds the implicit `∇·(φ ψ)` for a face flux `phi` (internal faces, then
/// boundary faces in patch order).
pub fn convection(
    m: &mut LduMatrix,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &Boundary,
    phi: &[f64],
    scheme: Interpolation,
) -> Result<()> {
    convection_interior(m, mesh, fv, phi, scheme)?;
    for (patch, cond) in mesh.patches().iter().zip(&bc.conditions) {
        for (i, f) in patch.faces().enumerate() {
            let (Some(&c), Some(&flux)) = (mesh.owner().get(f), phi.get(f)) else {
                continue;
            };
            // `valueInternalCoeffs` on the diagonal, `valueBoundaryCoeffs` in
            // the source, each times the face flux.
            let (internal, boundary) = match cond {
                ScalarBc::FixedValue(v) => (0.0, v.get(i).copied().unwrap_or(0.0)),
                ScalarBc::ZeroGradient | ScalarBc::Reflect => (1.0, 0.0),
                ScalarBc::FixedGradient(g) => {
                    let dc = fv.non_orth_delta_coeffs.get(f).copied().unwrap_or(0.0);
                    let g = g.get(i).copied().unwrap_or(0.0);
                    (1.0, if dc > 0.0 { g / dc } else { 0.0 })
                }
                ScalarBc::Mixed {
                    fraction,
                    ref_value,
                    ref_gradient,
                } => {
                    let frac = fraction.get(i).copied().unwrap_or(0.0);
                    let dc = fv.non_orth_delta_coeffs.get(f).copied().unwrap_or(0.0);
                    let g = ref_gradient.get(i).copied().unwrap_or(0.0);
                    (
                        1.0 - frac,
                        frac * ref_value.get(i).copied().unwrap_or(0.0)
                            + if dc > 0.0 { (1.0 - frac) * g / dc } else { 0.0 },
                    )
                }
                ScalarBc::Empty => continue,
                ScalarBc::Calculated(_) => {
                    return Err(FvError::Condition(format!(
                        "patch '{}': a 'calculated' condition cannot be solved for",
                        patch.name
                    )));
                }
            };
            if let (Some(d), Some(s)) = (m.diag.get_mut(c), m.source.get_mut(c)) {
                *d += flux * internal;
                *s -= flux * boundary;
            }
        }
    }
    Ok(())
}

/// Adds the implicit Euler time derivative `∂φ/∂t` with step `dt`.
pub fn ddt_euler(m: &mut LduMatrix, fv: &FvGeometry, old: &[f64], dt: f64) -> Result<()> {
    if !(dt > 0.0 && dt.is_finite()) {
        return Err(FvError::Setup(format!("time step {dt} is not positive")));
    }
    for ((d, s), (&v, &o)) in m
        .diag
        .iter_mut()
        .zip(m.source.iter_mut())
        .zip(fv.volumes().iter().zip(old))
    {
        let k = v / dt;
        *d += k;
        *s += k * o;
    }
    Ok(())
}

/// `w·(P − N) + N` on every internal face, then the boundary values given
/// (`0` where `None`): OpenFOAM's linear `interpolate` of a scalar.
pub fn interpolate_linear(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[f64],
    boundary: &[Option<f64>],
) -> Vec<f64> {
    let cell = |c: usize| cells.get(c).copied().unwrap_or(0.0);
    let n_internal = mesh.n_internal_faces();
    par::faces(
        mesh,
        |f, o, n| {
            let w = fv.weights.get(f).copied().unwrap_or(0.5);
            w * (cell(o) - cell(n)) + cell(n)
        },
        |e| {
            let v = boundary.get(e.face - n_internal).copied().flatten();
            v.unwrap_or(0.0)
        },
    )
}

/// How a scalar of the cells, such as `1/A`, is taken to the faces between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FaceMean {
    /// The nearer cell weighs more: OpenFOAM's `linear`.
    #[default]
    Linear,
    /// The further, and so the larger, cell weighs more: OpenFOAM's `reverseLinear`. As `1/A`
    /// grows with the cell, it keeps the pressures of a wide cell and a thin one beside it tied
    /// together, where `linear` lets go of them.
    ReverseLinear,
}

impl FaceMean {
    /// The value on every face, with the boundary's as in [`interpolate_linear`].
    pub fn apply(
        self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        cells: &[f64],
        boundary: &[Option<f64>],
    ) -> Vec<f64> {
        let mut faces = interpolate_linear(mesh, fv, cells, boundary);
        if self == Self::ReverseLinear {
            let cell = |c: usize| cells.get(c).copied().unwrap_or(0.0);
            let sides = mesh.owner().iter().zip(mesh.neighbour());
            for (x, (&o, &n)) in faces.iter_mut().zip(sides) {
                *x = cell(o) + cell(n) - *x;
            }
        }
        faces
    }
}

/// `∇·φ` of a face flux given on every face: the net outflow of each cell
/// over its volume (OpenFOAM's `surfaceIntegrate`). Empty faces carry none.
pub fn surface_integrate(mesh: &PolyMesh, fv: &FvGeometry, phi: &[f64]) -> Vec<f64> {
    let n_internal = mesh.n_internal_faces();
    let flux = |f: usize| phi.get(f).copied().unwrap_or(0.0);
    let volumes = fv.volumes();
    let mut out = vec![0.0; mesh.n_cells()];
    par::scatter(
        mesh.addressing(),
        &mut out,
        leave,
        |f, _, _| flux(f),
        |v, flux, side| match side {
            Side::Owner => *v += flux,
            Side::Neighbour => *v -= flux,
        },
        Some(|v: &mut f64, k: usize| *v += flux(n_internal + k)),
        |c, v| *v /= volumes.get(c).copied().unwrap_or(1.0),
    );
    out
}

/// Implicit `∇·(Γ∇φ)` with `gamma` given on every face, OpenFOAM's sign
/// (negative diagonal): `fvm::laplacian(Γ_f, φ)`. Only the orthogonal and
/// uncorrected gradients are supported.
pub fn laplacian(
    m: &mut LduMatrix,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &Boundary,
    gamma: &[f64],
    sn_grad: SnGrad,
) -> Result<()> {
    if sn_grad == SnGrad::Corrected {
        return Err(FvError::Setup(
            "the corrected Laplacian with a varying coefficient is not supported yet".into(),
        ));
    }
    let dc = sn_grad.coeffs(fv);
    let gm =
        |f: usize| gamma.get(f).copied().unwrap_or(0.0) * fv.mag_sf.get(f).copied().unwrap_or(0.0);
    couple(m, |f| dc.get(f).copied().unwrap_or(0.0) * gm(f));
    for (patch, cond) in mesh.patches().iter().zip(&bc.conditions) {
        for (i, f) in patch.faces().enumerate() {
            let Some(&c) = mesh.owner().get(f) else {
                continue;
            };
            let d = dc.get(f).copied().unwrap_or(0.0);
            // `internalCoeffs` on the diagonal, `boundaryCoeffs` in the source.
            let (internal, boundary) = match cond {
                ScalarBc::FixedValue(v) => {
                    let v = v.get(i).copied().unwrap_or(0.0);
                    (gm(f) * -d, -gm(f) * (d * v))
                }
                ScalarBc::FixedGradient(g) => (0.0, -gm(f) * g.get(i).copied().unwrap_or(0.0)),
                ScalarBc::Mixed {
                    fraction,
                    ref_value,
                    ref_gradient,
                } => {
                    let f_m = fraction.get(i).copied().unwrap_or(0.0);
                    let r = ref_value.get(i).copied().unwrap_or(0.0);
                    let g = ref_gradient.get(i).copied().unwrap_or(0.0);
                    (gm(f) * (-f_m * d), -gm(f) * (f_m * d * r + (1.0 - f_m) * g))
                }
                ScalarBc::ZeroGradient | ScalarBc::Reflect | ScalarBc::Empty => continue,
                ScalarBc::Calculated(_) => {
                    return Err(FvError::Condition(format!(
                        "patch '{}': a 'calculated' condition cannot be solved for",
                        patch.name
                    )));
                }
            };
            if let (Some(dg), Some(s)) = (m.diag.get_mut(c), m.source.get_mut(c)) {
                *dg += internal;
                *s += boundary;
            }
        }
    }
    Ok(())
}

/// The face flux of a solved [`laplacian`]: `Γ_f |S_f| ∂φ/∂n` on every face
/// (OpenFOAM's `fvMatrix::flux`), zero on empty faces.
pub fn laplacian_flux(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    bc: &Boundary,
    gamma: &[f64],
    sn_grad: SnGrad,
    cells: &[f64],
) -> Vec<f64> {
    let dc = sn_grad.coeffs(fv);
    let gm =
        |f: usize| gamma.get(f).copied().unwrap_or(0.0) * fv.mag_sf.get(f).copied().unwrap_or(0.0);
    let cell = |c: usize| cells.get(c).copied().unwrap_or(0.0);
    par::faces(
        mesh,
        |f, o, n| {
            let coeff = dc.get(f).copied().unwrap_or(0.0) * gm(f);
            coeff * cell(n) - coeff * cell(o)
        },
        |e| {
            let (f, i, inside) = (e.face, e.i, cell(e.cell));
            let d = dc.get(f).copied().unwrap_or(0.0);
            match bc.conditions.get(e.patch) {
                Some(ScalarBc::FixedValue(v)) => {
                    let v = v.get(i).copied().unwrap_or(0.0);
                    gm(f) * -d * inside - -gm(f) * (d * v)
                }
                Some(ScalarBc::FixedGradient(g)) => -(-gm(f) * g.get(i).copied().unwrap_or(0.0)),
                Some(ScalarBc::Mixed {
                    fraction,
                    ref_value,
                    ref_gradient,
                }) => {
                    let f_m = fraction.get(i).copied().unwrap_or(0.0);
                    let r = ref_value.get(i).copied().unwrap_or(0.0);
                    let g = ref_gradient.get(i).copied().unwrap_or(0.0);
                    gm(f) * (-f_m * d) * inside - -gm(f) * (f_m * d * r + (1.0 - f_m) * g)
                }
                _ => 0.0,
            }
        },
    )
}

/// Pins the solution of a matrix with no fixed value at `cell` to `value`
/// (OpenFOAM's `setReference`).
pub fn set_reference(m: &mut LduMatrix, cell: usize, value: f64) {
    if let (Some(d), Some(s)) = (m.diag.get_mut(cell), m.source.get_mut(cell)) {
        *s += *d * value;
        *d += *d;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a solver that applies the correction resolves `linearUpwind`;
    /// the others refuse it rather than run it as plain upwind.
    #[test]
    fn linear_upwind_is_taken_only_where_its_gradient_is_resolved() {
        let words = ["bounded", "Gauss", "linearUpwind", "grad(U)"];
        let e = Convection::from_scheme(&words).unwrap_err().to_string();
        assert!(e.contains("not supported yet"), "{e}");
        let c = Convection::from_scheme_with(&words, |name| {
            assert_eq!(name, "grad(U)");
            Some(Ok(GradScheme::CellLimited(1.0)))
        })
        .unwrap();
        assert!(c.bounded);
        assert_eq!(
            c.interpolation.grad_scheme(),
            Some(GradScheme::CellLimited(1.0))
        );
        assert_eq!(Interpolation::Upwind.grad_scheme(), None);
    }

    /// Between a cell 3 wide and one 1 wide the near one weighs 3/4 with `linear` and 1/4 the
    /// other way round.
    #[test]
    fn reverse_linear_gives_the_wide_cell_the_weight() {
        let bounds = vortia_core::Aabb {
            min: Vec3::default(),
            max: Vec3::new(4.0, 1.0, 1.0),
        };
        let mut raw = vortia_mesh::blocks::structured_box_raw(bounds, [2, 1, 1]).unwrap();
        for p in raw.points.iter_mut().filter(|p| p.x == 2.0) {
            p.x = 3.0;
        }
        let mesh = PolyMesh::from_raw(raw).unwrap();
        let fv = FvGeometry::new(&mesh);
        let mut boundary = vec![None; mesh.n_faces() - mesh.n_internal_faces()];
        boundary[0] = Some(7.0);
        let mean = |m: FaceMean| m.apply(&mesh, &fv, &[8.0, 4.0], &boundary);
        let (near, far) = (mean(FaceMean::Linear), mean(FaceMean::ReverseLinear));
        assert!((near[0] - 5.0).abs() < 1e-12, "{near:?}");
        assert!((far[0] - 7.0).abs() < 1e-12, "{far:?}");
        assert_eq!(near[1..], far[1..], "the boundary is as given");
    }
}
