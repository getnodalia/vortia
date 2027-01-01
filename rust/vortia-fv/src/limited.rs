//! Gradient schemes beyond `Gauss linear`: `cellLimited Gauss linear k`,
//! `Gauss skewCorrected linear`, and the `linearUpwind` face correction that reads them.
//!
//! Derived from OpenFOAM's `cellLimitedGrad` (with the `minmod` limiter),
//! `gaussGrad` and `linearUpwind` (OpenFOAM, Copyright (C) 2011-2017 OpenFOAM
//! Foundation and OpenCFD Ltd., GPL-3.0-or-later).

use vortia_core::Vec3;
use vortia_mesh::PolyMesh;

use crate::error::{FvError, Result};
use crate::fvgeom::FvGeometry;
use crate::par::{self, Side, leave, no_edges};

/// OpenFOAM's `SMALL`.
const SMALL: f64 = 1e-15;

/// A `gradSchemes` entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradScheme {
    /// `Gauss linear`.
    GaussLinear,
    /// `cellLimited Gauss linear k`: the Gauss gradient, scaled in each cell
    /// so that the value it extrapolates to a face stays between the
    /// neighbours' values (widened by `1/k − 1`).
    CellLimited(f64),
    /// `Gauss skewCorrected linear`: the Gauss gradient from the values at the
    /// centres of the faces, and not where the lines between the cells cross
    /// them. On triangles the two differ by an amount that does not vanish as
    /// the mesh is refined, and the plain gradient is off by a tenth.
    SkewCorrected,
}

/// How many times `skewCorrected` takes the gradient again from face values
/// moved with the gradient before. Vortia's own number: OpenFOAM moves them
/// once.
pub(crate) const SKEW_SWEEPS: usize = 2;

impl GradScheme {
    /// From a `gradSchemes` entry such as `cellLimited Gauss linear 1`.
    pub fn from_scheme(words: &[&str]) -> Result<Self> {
        match words {
            ["Gauss", "linear"] => Ok(Self::GaussLinear),
            ["Gauss", "skewCorrected", "linear"] => Ok(Self::SkewCorrected),
            ["cellLimited", "Gauss", "linear", k] => {
                let k: f64 = k.parse().map_err(|_| {
                    FvError::Setup(format!("grad scheme limit '{k}' is not a number"))
                })?;
                if !(0.0..=1.0).contains(&k) {
                    return Err(FvError::Setup(format!(
                        "grad scheme limit {k} is outside 0 to 1"
                    )));
                }
                Ok(Self::CellLimited(k))
            }
            other => Err(FvError::Setup(format!(
                "grad scheme '{}' is not supported yet; use Gauss linear, \
                 Gauss skewCorrected linear or cellLimited Gauss linear 1",
                other.join(" ")
            ))),
        }
    }
}

/// The Gauss gradient of a cell field with the given values on the boundary
/// faces (`None` where there are none).
pub fn gauss_grad(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[f64],
    boundary: &[Option<f64>],
) -> Vec<Vec3> {
    let mut g: Vec<Vec3> = par::blank(mesh.n_cells());
    let sf = &fv.geo.face_areas;
    let n_internal = mesh.n_internal_faces();
    let volumes = fv.volumes();
    par::scatter(
        mesh.addressing(),
        &mut g,
        leave,
        |f, o, n| {
            let (Some(&w), Some(&s), Some(&po), Some(&pn)) =
                (fv.weights.get(f), sf.get(f), cells.get(o), cells.get(n))
            else {
                return Vec3::default();
            };
            // `w·P + (1 − w)·N`, the form OpenFOAM v1912's gradient uses: the
            // algebraically equal `w·(P − N) + N` changes solver iteration counts.
            s * (w * po + (1.0 - w) * pn)
        },
        |g, &face, side| match side {
            Side::Owner => *g = *g + face,
            Side::Neighbour => *g = *g - face,
        },
        Some(|g: &mut Vec3, k: usize| {
            if let (Some(Some(v)), Some(&s)) = (boundary.get(k), sf.get(n_internal + k)) {
                *g = *g + s * *v;
            }
        }),
        |c, g| {
            if let Some(&vol) = volumes.get(c)
                && vol > 0.0
            {
                *g = *g / vol;
            }
        },
    );
    let face = |f: usize| {
        let (o, n) = (mesh.owner().get(f), mesh.neighbour().get(f));
        let held = |c: Option<&usize>| c.and_then(|&c| cells.get(c)).copied().unwrap_or(0.0);
        let w = fv.weights.get(f).copied().unwrap_or(0.5);
        sf.get(f).copied().unwrap_or_default() * (w * held(o) + (1.0 - w) * held(n))
    };
    fv.mend(mesh, &mut g, face, |c| -1.0 / fv.volume(c));
    g
}

/// The scale `cellLimited` gives each cell's gradient `g` of `cells`, with
/// `minmod` as the limiter: 1 where the extrapolated values stay inside
/// the range of the cell's neighbours, less where they do not.
pub fn cell_limiter(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[f64],
    boundary: &[Option<f64>],
    g: &[Vec3],
    k: f64,
) -> Vec<f64> {
    let of = |c: usize| cells.get(c).copied().unwrap_or(0.0);
    cell_limiter_beside(mesh, fv, cells, boundary, g, k, |_, o, n| (of(o), of(n)))
}

/// [`cell_limiter`] where `beside(face, owner, neighbour)` says what each of the two cells holds
/// as the other sees it: a component of a vector is another one across sides that turn.
pub(crate) fn cell_limiter_beside(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[f64],
    boundary: &[Option<f64>],
    g: &[Vec3],
    k: f64,
    beside: impl Fn(usize, usize, usize) -> (f64, f64) + Sync + Send,
) -> Vec<f64> {
    let n = cells.len();
    if k < SMALL {
        return vec![1.0; n];
    }
    let of = |v: &[f64], c: usize| v.get(c).copied().unwrap_or(0.0);
    let widen = |(hi, lo): &mut (f64, f64), v: f64| {
        *hi = hi.max(v);
        *lo = lo.min(v);
    };
    // How far above and below its own value each cell's neighbours go.
    let mut range = vec![(0.0_f64, 0.0_f64); n];
    par::scatter(
        mesh.addressing(),
        &mut range,
        |c, x| *x = (of(cells, c), of(cells, c)),
        beside,
        |x, &(vo, vn), side| match side {
            Side::Owner => widen(x, vn),
            Side::Neighbour => widen(x, vo),
        },
        Some(|x: &mut (f64, f64), k: usize| {
            if let Some(Some(v)) = boundary.get(k) {
                widen(x, *v);
            }
        }),
        |c, (hi, lo)| {
            *hi -= of(cells, c);
            *lo -= of(cells, c);
            if k < 1.0 {
                let extra = (1.0 / k - 1.0) * (*hi - *lo);
                *hi += extra;
                *lo -= extra;
            }
        },
    );

    let centres = &fv.geo.cell_centres;
    let n_internal = mesh.n_internal_faces();
    // What cell `c` may keep of its gradient for its value at `face`.
    let ratio = |c: usize, face: Option<Vec3>| {
        let (Some(&centre), Some(face_centre), Some(&grad), Some(&(hi, lo))) =
            (centres.get(c), face, g.get(c), range.get(c))
        else {
            return 1.0;
        };
        let extrapolate = (face_centre - centre).dot(grad);
        if extrapolate > SMALL {
            hi / extrapolate
        } else if extrapolate < -SMALL {
            lo / extrapolate
        } else {
            1.0
        }
    };
    let limit = |l: &mut f64, r: f64| *l = l.min(r.min(1.0));
    let behind = mesh.owner().get(n_internal..).unwrap_or_default();
    let mut limiter = vec![1.0_f64; n];
    par::scatter(
        mesh.addressing(),
        &mut limiter,
        leave,
        |f, o, n| (f, o, n),
        |l, &(f, o, n), side| match side {
            Side::Owner => limit(l, ratio(o, fv.face_centre_from(f, false))),
            Side::Neighbour => limit(l, ratio(n, fv.face_centre_from(f, true))),
        },
        Some(|l: &mut f64, k: usize| {
            if let (Some(Some(_)), Some(&c)) = (boundary.get(k), behind.get(k)) {
                limit(l, ratio(c, fv.face_centre_from(n_internal + k, false)));
            }
        }),
        leave,
    );
    limiter
}

/// The gradient of a cell field under `scheme`, given its values on the
/// boundary faces.
pub fn grad(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    cells: &[f64],
    boundary: &[Option<f64>],
) -> Vec<Vec3> {
    let mut g = gauss_grad(mesh, fv, cells, boundary);
    if let GradScheme::CellLimited(k) = scheme {
        let limiter = cell_limiter(mesh, fv, cells, boundary, &g, k);
        par::each(&mut g, |c, gc| {
            *gc = *gc * limiter.get(c).copied().unwrap_or(1.0)
        });
    }
    if scheme == GradScheme::SkewCorrected {
        let plain = g.clone();
        for _ in 0..SKEW_SWEEPS {
            let mut next = plain.clone();
            par::scatter(
                mesh.addressing(),
                &mut next,
                leave,
                |f, o, n| {
                    let (Some(&w), Some(&k), Some(&s), Some(&a), Some(&b)) = (
                        fv.weights.get(f),
                        fv.skew_vecs.get(f),
                        fv.geo.face_areas.get(f),
                        g.get(o),
                        g.get(n),
                    ) else {
                        return (Vec3::default(), o, n);
                    };
                    let b = fv.seen(f, b);
                    (s * k.dot(b + (a - b) * w), o, n)
                },
                |x, &(moved, o, n), side| {
                    let (c, sign) = match side {
                        Side::Owner => (o, 1.0),
                        Side::Neighbour => (n, -1.0),
                    };
                    if let Some(&v) = fv.volumes().get(c) {
                        *x = *x + moved * (sign / v);
                    }
                },
                no_edges(),
                leave,
            );
            let moved = |f: usize| {
                let of = |c: Option<&usize>| c.and_then(|&c| g.get(c)).copied().unwrap_or_default();
                let (a, b) = (of(mesh.owner().get(f)), of(mesh.neighbour().get(f)));
                let (b, w) = (fv.seen(f, b), fv.weights.get(f).copied().unwrap_or(0.5));
                let k = fv.skew_vecs.get(f).copied().unwrap_or_default();
                let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
                s * k.dot(b + (a - b) * w)
            };
            fv.mend(mesh, &mut next, moved, |c| -1.0 / fv.volume(c));
            g = next;
        }
    }
    g
}

/// `linearUpwind`'s correction of the upwind face value, on every internal
/// face: `(C_f − C_up) · ∇ψ_up`, with the gradient under `scheme` and the
/// upwind cell the one the flux `phi` leaves (the neighbour when it is zero).
pub fn linear_upwind_correction(
    scheme: GradScheme,
    mesh: &PolyMesh,
    fv: &FvGeometry,
    phi: &[f64],
    cells: &[f64],
    boundary: &[Option<f64>],
) -> Vec<f64> {
    let g = grad(scheme, mesh, fv, cells, boundary);
    correction_from(mesh, fv, phi, &g)
}

/// The same from a gradient already in hand.
pub fn correction_from(mesh: &PolyMesh, fv: &FvGeometry, phi: &[f64], g: &[Vec3]) -> Vec<f64> {
    let centres = &fv.geo.cell_centres;
    par::inner(mesh, |f, o, n| {
        let owner = phi.get(f).copied().unwrap_or(0.0) > 0.0;
        let up = if owner { o } else { n };
        match (centres.get(up), fv.face_centre_from(f, !owner), g.get(up)) {
            (Some(&c), Some(face), Some(&grad)) => (face - c).dot(grad),
            _ => 0.0,
        }
    })
}

#[cfg(test)]
mod tests {
    use vortia_core::Aabb;
    use vortia_mesh::blocks::structured_box;

    use super::*;

    /// Four cells in a row along x, unit cross-section.
    fn row() -> (PolyMesh, FvGeometry) {
        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(4.0, 1.0, 1.0),
        };
        let mesh = structured_box(bounds, [4, 1, 1]).unwrap();
        let fv = FvGeometry::new(&mesh);
        (mesh, fv)
    }

    /// Boundary faces in patch order, with the value `f` of their centre.
    fn edge(mesh: &PolyMesh, fv: &FvGeometry, f: impl Fn(Vec3) -> f64) -> Vec<Option<f64>> {
        (mesh.n_internal_faces()..mesh.n_faces())
            .map(|face| fv.geo.face_centres.get(face).map(|&c| f(c)))
            .collect()
    }

    #[test]
    fn grad_schemes_are_read_with_their_limit() {
        use GradScheme::*;
        assert_eq!(
            GradScheme::from_scheme(&["Gauss", "linear"]).unwrap(),
            GaussLinear
        );
        assert_eq!(
            GradScheme::from_scheme(&["cellLimited", "Gauss", "linear", "1"]).unwrap(),
            CellLimited(1.0)
        );
        assert_eq!(
            GradScheme::from_scheme(&["Gauss", "skewCorrected", "linear"]).unwrap(),
            SkewCorrected
        );
        for bad in [
            vec!["cellLimited", "Gauss", "linear"],
            vec!["cellLimited", "Gauss", "linear", "2"],
            vec!["cellLimited", "Gauss", "linear", "x"],
            vec!["leastSquares"],
        ] {
            assert!(GradScheme::from_scheme(&bad).is_err(), "{bad:?}");
        }
    }

    /// Cells whose faces the lines between the centres miss the middle of:
    /// a linear field's gradient is its slope only with `skewCorrected`, and
    /// so is the flux of a linear velocity.
    #[test]
    fn a_skewed_mesh_keeps_the_slope_of_a_linear_field() {
        use crate::vector::{FaceScheme, dot_interpolate_with};
        use vortia_mesh::blocks::structured_box_raw;
        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(4.0, 4.0, 1.0),
        };
        let mut raw = structured_box_raw(bounds, [4, 4, 1]).unwrap();
        for p in &mut raw.points {
            if p.x > 0.5 && p.x < 3.5 && p.y > 0.5 && p.y < 3.5 {
                p.x += 0.2 * (3.0 * p.y + p.x).sin();
                p.y += 0.2 * (5.0 * p.x).cos();
            }
        }
        let mesh = PolyMesh::from_raw(raw).unwrap();
        let fv = FvGeometry::new(&mesh);
        let value = |c: Vec3| 2.0 * c.x - 3.0 * c.y;
        let cells: Vec<f64> = fv.geo.cell_centres.iter().map(|&c| value(c)).collect();
        let boundary = edge(&mesh, &fv, value);
        let worst = |scheme| {
            grad(scheme, &mesh, &fv, &cells, &boundary)
                .iter()
                .map(|g| (*g - Vec3::new(2.0, -3.0, 0.0)).norm())
                .fold(0.0, f64::max)
        };
        let (plain, moved) = (
            worst(GradScheme::GaussLinear),
            worst(GradScheme::SkewCorrected),
        );
        assert!(plain > 0.1, "{plain}");
        assert!(moved < 0.05 * plain, "{moved} against {plain}");

        let flow = |c: Vec3| Vec3::new(value(c), c.x + c.y, 0.0);
        let u: Vec<Vec3> = fv.geo.cell_centres.iter().map(|&c| flow(c)).collect();
        let edge: Vec<Option<Vec3>> = (mesh.n_internal_faces()..mesh.n_faces())
            .map(|f| fv.geo.face_centres.get(f).map(|&c| flow(c)))
            .collect();
        let worst = |scheme| {
            dot_interpolate_with(scheme, &mesh, &fv, &u, &edge)
                .iter()
                .zip(fv.geo.face_centres.iter().zip(&fv.geo.face_areas))
                .map(|(x, (&c, &s))| (x - flow(c).dot(s)).abs())
                .fold(0.0, f64::max)
        };
        let (plain, moved) = (worst(FaceScheme::Linear), worst(FaceScheme::SkewCorrected));
        assert!(moved < 0.05 * plain, "{moved} against {plain}");
    }

    /// A field that is linear in space has the same gradient everywhere, and
    /// the limiter has nothing to limit: its extrapolated face values are the
    /// neighbours' values at most.
    #[test]
    fn a_linear_field_keeps_its_gradient_under_the_limiter() {
        let (mesh, fv) = row();
        let value = |c: Vec3| 2.0 * c.x + 1.0;
        let cells: Vec<f64> = fv.geo.cell_centres.iter().map(|&c| value(c)).collect();
        let boundary = edge(&mesh, &fv, value);
        let plain = grad(GradScheme::GaussLinear, &mesh, &fv, &cells, &boundary);
        let limited = grad(GradScheme::CellLimited(1.0), &mesh, &fv, &cells, &boundary);
        for (a, b) in plain.iter().zip(&limited) {
            assert!((a.x - 2.0).abs() < 1e-12, "{a:?}");
            assert!((b.x - 2.0).abs() < 1e-12, "{b:?}");
        }
    }

    /// At a peak, the Gauss gradient would push the face values past the
    /// neighbours'; the limiter scales it back until they just reach them.
    /// Every cell here also touches boundary faces of value 0.
    #[test]
    fn a_peak_is_limited_to_the_range_of_its_neighbours() {
        let (mesh, fv) = row();
        let cells = [0.0, 10.0, 1.0, 0.0];
        let boundary = edge(&mesh, &fv, |_| 0.0);
        let plain = gauss_grad(&mesh, &fv, &cells, &boundary);
        let scaled = grad(GradScheme::CellLimited(1.0), &mesh, &fv, &cells, &boundary);
        let mut limited_somewhere = false;
        for (c, (p, s)) in plain.iter().zip(&scaled).enumerate() {
            let around = [c.checked_sub(1), Some(c + 1)]
                .into_iter()
                .flatten()
                .filter_map(|n| cells.get(n).copied())
                .chain([0.0]);
            let own = cells.get(c).copied().unwrap_or(0.0);
            let (lo, hi) = around.fold((own, own), |(lo, hi), v| (lo.min(v), hi.max(v)));
            // Half a cell along x reaches the face the gradient points to.
            let reach = 0.5 * s.x.abs();
            assert!(own + reach <= hi + 1e-12, "cell {c} overshoots {hi}");
            assert!(own - reach >= lo - 1e-12, "cell {c} undershoots {lo}");
            assert!(s.x.abs() <= p.x.abs() + 1e-12, "cell {c} grew");
            limited_somewhere |= (s.x - p.x).abs() > 1e-9;
        }
        assert!(limited_somewhere, "the peak was not limited");
    }

    /// The correction carries the upwind cell's gradient to the face: exact
    /// for a linear field, from whichever side the flux comes.
    #[test]
    fn linear_upwind_reaches_the_face_value_of_a_linear_field() {
        let (mesh, fv) = row();
        let value = |c: Vec3| 3.0 * c.x - 1.0;
        let cells: Vec<f64> = fv.geo.cell_centres.iter().map(|&c| value(c)).collect();
        let boundary = edge(&mesh, &fv, value);
        for sign in [1.0, -1.0] {
            let phi = vec![sign; mesh.n_faces()];
            let corr = linear_upwind_correction(
                GradScheme::GaussLinear,
                &mesh,
                &fv,
                &phi,
                &cells,
                &boundary,
            );
            assert_eq!(corr.len(), mesh.n_internal_faces());
            for (f, c) in corr.iter().enumerate() {
                let (Some(&o), Some(&n)) = (mesh.owner().get(f), mesh.neighbour().get(f)) else {
                    continue;
                };
                let up = if sign > 0.0 { o } else { n };
                let face = fv.geo.face_centres[f];
                let upwind = cells[up];
                assert!(
                    (upwind + c - value(face)).abs() < 1e-12,
                    "face {f}: {upwind} + {c}"
                );
            }
        }
    }
}
