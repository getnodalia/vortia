//! The face coefficients the discretisation needs on top of the raw geometry.
//!
//! Derived from OpenFOAM's `surfaceInterpolation` (`makeWeights`,
//! `makeDeltaCoeffs`, `makeNonOrthDeltaCoeffs`,
//! `makeNonOrthCorrectionVectors`; OpenFOAM, Copyright (C) 2011-2017 OpenFOAM
//! Foundation and OpenCFD Ltd., GPL-3.0-or-later).

use vortia_core::Vec3;
use vortia_mesh::{Across, MeshGeometry, Patch, PolyMesh};

use crate::stress::Tensor;

#[derive(Debug, Clone, PartialEq)]
pub struct FvGeometry {
    pub geo: MeshGeometry,
    /// |S_f| for every face.
    pub mag_sf: Vec<f64>,
    /// Linear interpolation weight of the owner, per internal face.
    pub weights: Vec<f64>,
    /// 1/max(n·d, 0.05|d|) for every face, with d from the owner centre to
    /// the neighbour centre (internal) or to the face centre (boundary): the
    /// coefficient of the orthogonal part of the face-normal gradient. Measured
    /// against OpenFOAM v1912, boundary conditions use this one too.
    pub non_orth_delta_coeffs: Vec<f64>,
    /// 1/|d| for every face: what the `orthogonal` surface-normal gradient uses.
    pub delta_coeffs: Vec<f64>,
    /// n − d·nonOrthDeltaCoeff per internal face: the direction of the
    /// explicit non-orthogonal correction.
    pub corr_vecs: Vec<Vec3>,
    /// From where the line between the two cells crosses the face to the
    /// centre of the face, per internal face: zero where linear
    /// interpolation gives the value at the centre.
    pub skew_vecs: Vec<Vec3>,
    /// The internal faces across a period, ascending, and what takes the
    /// neighbour to where the owner sees it. Empty but for a mesh with
    /// periodic sides.
    across: Vec<(usize, Across)>,
    /// For each internal face, one more than its place in `across`, or zero.
    /// Empty but for a mesh with sides that turn into each other.
    turned: Vec<u32>,
}

/// What the cells hold, turned with the side of a mesh it is on: a number stays, and a vector or
/// a tensor turns.
pub trait Turns: Copy {
    /// By the turn `t`.
    fn turned(self, t: &Tensor) -> Self;
    /// `self + (by − less) times`.
    fn plus(self, by: Self, less: Self, times: f64) -> Self;
}

impl Turns for f64 {
    fn turned(self, _: &Tensor) -> Self {
        self
    }
    fn plus(self, by: Self, less: Self, times: f64) -> Self {
        self + (by - less) * times
    }
}

impl Turns for Vec3 {
    fn turned(self, t: &Tensor) -> Self {
        transform(t, self)
    }
    fn plus(self, by: Self, less: Self, times: f64) -> Self {
        self + (by - less) * times
    }
}

impl Turns for Tensor {
    fn turned(self, t: &Tensor) -> Self {
        mat_mul(&mat_mul(t, &self), &transpose(t))
    }
    fn plus(mut self, by: Self, less: Self, times: f64) -> Self {
        let given = by.iter().flatten().zip(less.iter().flatten());
        for (x, (b, l)) in self.iter_mut().flatten().zip(given) {
            *x += (b - l) * times;
        }
        self
    }
}

impl FvGeometry {
    pub fn new(mesh: &PolyMesh) -> Self {
        let geo = MeshGeometry::compute(mesh);
        let n_faces = mesh.n_faces();
        let n_internal = mesh.n_internal_faces();
        let own = mesh.owner();
        let nei = mesh.neighbour();

        let mut mag_sf = Vec::with_capacity(n_faces);
        let mut weights = Vec::with_capacity(n_internal);
        let mut non_orth_delta_coeffs = Vec::with_capacity(n_faces);
        let mut corr_vecs = Vec::with_capacity(n_internal);
        let mut delta_coeffs = Vec::with_capacity(n_faces);
        let mut skew_vecs = Vec::with_capacity(n_internal);

        let centre = |c: usize| geo.cell_centres.get(c).copied().unwrap_or_default();
        for f in 0..n_faces {
            let sf = geo.face_areas.get(f).copied().unwrap_or_default();
            let cf = geo.face_centres.get(f).copied().unwrap_or_default();
            let c_own = own.get(f).map(|&o| centre(o)).unwrap_or_default();
            let mag = sf.norm();
            let unit = if mag > 0.0 { sf / mag } else { Vec3::default() };
            mag_sf.push(mag);

            let delta = match nei.get(f) {
                Some(&n) => {
                    let c_nei = mesh.across(f).map_or(centre(n), |a| a.seen(centre(n)));
                    let sfd_own = sf.dot(cf - c_own).abs();
                    let sfd_nei = sf.dot(c_nei - cf).abs();
                    let sum = sfd_own + sfd_nei;
                    let w = if sum > 0.0 { sfd_nei / sum } else { 0.5 };
                    weights.push(w);
                    skew_vecs.push(cf - (c_nei + (c_own - c_nei) * w));
                    c_nei - c_own
                }
                // OpenFOAM's `fvPatch::delta`: the patch-normal part only.
                None => unit * unit.dot(cf - c_own),
            };
            let mag_d = delta.norm();
            delta_coeffs.push(if mag_d > 0.0 { 1.0 / mag_d } else { 0.0 });
            let denom = unit.dot(delta).max(0.05 * mag_d);
            let nodc = if denom > 0.0 { 1.0 / denom } else { 0.0 };
            non_orth_delta_coeffs.push(nodc);
            if f < n_internal {
                corr_vecs.push(unit - delta * nodc);
            }
        }

        let across: Vec<(usize, Across)> = mesh.joined_faces().collect();
        let mut turned = Vec::new();
        if across.iter().any(|(_, a)| a.turn.is_some()) {
            turned = vec![0; n_internal];
            for (k, (f, a)) in (1..).zip(&across) {
                if let Some(slot) = turned.get_mut(*f).filter(|_| a.turn.is_some()) {
                    *slot = k;
                }
            }
        }
        Self {
            geo,
            across,
            turned,
            mag_sf,
            weights,
            non_orth_delta_coeffs,
            delta_coeffs,
            corr_vecs,
            skew_vecs,
        }
    }

    /// Where the owner, or the neighbour, of internal face `f` has the face's
    /// centre: a period apart across a periodic side.
    pub fn face_centre_from(&self, f: usize, neighbour: bool) -> Option<Vec3> {
        let centre = self.geo.face_centres.get(f).copied()?;
        if !neighbour || self.across.is_empty() {
            return Some(centre);
        }
        let across = self.across.binary_search_by_key(&f, |a| a.0).ok();
        Some(match across.and_then(|i| self.across.get(i)) {
            Some((_, a)) => a.back(centre),
            None => centre,
        })
    }

    /// From the centre of the owner of internal face `f` to that of its
    /// neighbour.
    pub fn delta(&self, f: usize, owner: usize, neighbour: usize) -> Vec3 {
        let centres = &self.geo.cell_centres;
        let (Some(&o), Some(&n)) = (centres.get(owner), centres.get(neighbour)) else {
            return Vec3::default();
        };
        if self.across.is_empty() {
            return n - o;
        }
        match self.across.binary_search_by_key(&f, |a| a.0) {
            Ok(i) => self.across.get(i).map_or(n, |a| a.1.seen(n)) - o,
            Err(_) => n - o,
        }
    }

    /// Whether some of the mesh's sides turn into each other.
    pub fn turns(&self) -> bool {
        !self.turned.is_empty()
    }

    /// The turn that takes the neighbour of face `f` to where the owner sees it.
    fn turn(&self, f: usize) -> Option<&Tensor> {
        let k = self.turned.get(f).filter(|&&k| k > 0)?;
        self.across.get(*k as usize - 1)?.1.turn.as_ref()
    }

    /// What the neighbour of internal face `f` holds, as its owner sees it.
    pub fn seen<T: Turns>(&self, f: usize, held: T) -> T {
        self.turn(f).map_or(held, |t| held.turned(t))
    }

    /// What the owner of internal face `f` holds, as its neighbour sees it.
    pub fn back<T: Turns>(&self, f: usize, held: T) -> T {
        match self.turn(f) {
            Some(t) => held.turned(&transpose(t)),
            None => held,
        }
    }

    /// Mends a sum over the faces into the cells that added `share(neighbour)` times `gave(face)`
    /// to the neighbour of every face as the owner sees it, across the faces that turn.
    pub fn mend<T>(
        &self,
        mesh: &PolyMesh,
        out: &mut [T],
        gave: impl Fn(usize) -> T,
        share: impl Fn(usize) -> f64,
    ) where
        T: Turns,
    {
        if self.turned.is_empty() {
            return;
        }
        for &(f, _) in &self.across {
            if let Some(&n) = mesh.neighbour().get(f)
                && let Some(x) = out.get_mut(n)
            {
                let given = gave(f);
                *x = x.plus(self.back(f, given), given, share(n));
            }
        }
    }

    /// The volume of cell `c`, one where there is none.
    pub(crate) fn volume(&self, c: usize) -> f64 {
        let v = self.volumes().get(c).copied().unwrap_or(1.0);
        if v > 0.0 { v } else { 1.0 }
    }

    pub fn volumes(&self) -> &[f64] {
        &self.geo.cell_volumes
    }

    /// The rotation a wedge side applies to a cell's vector to give the
    /// value on its face (OpenFOAM's `wedgePolyPatch::faceT`): from the
    /// wedge's centre plane onto this side.
    pub fn wedge_face_rotation(&self, patch: &Patch) -> [[f64; 3]; 3] {
        wedge_face_rotation(&self.geo.face_areas, patch)
    }
}

/// [`FvGeometry::wedge_face_rotation`] from the face area vectors alone.
pub fn wedge_face_rotation(face_areas: &[Vec3], patch: &Patch) -> [[f64; 3]; 3] {
    let mut sum = Vec3::default();
    for f in patch.faces() {
        let sf = face_areas.get(f).copied().unwrap_or_default();
        let mag = sf.norm();
        if mag > 0.0 {
            sum = sum + sf / mag;
        }
    }
    let n = if patch.size > 0 {
        sum / patch.size as f64
    } else {
        sum
    };
    let sign = |v: f64| if v >= 0.0 { 1.0 } else { -1.0 };
    let part = |v: f64| sign(v) * (v.abs().max(0.5) - 0.5);
    let centre = Vec3::new(part(n.x), part(n.y), part(n.z));
    let centre = centre / centre.norm().max(f64::MIN_POSITIVE);
    rotation_tensor(centre, n)
}

/// `A & B`.
pub fn mat_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (out_row, a_row) in out.iter_mut().zip(a) {
        for (j, v) in out_row.iter_mut().enumerate() {
            *v = a_row
                .iter()
                .zip(b)
                .map(|(x, b_row)| x * b_row.get(j).copied().unwrap_or(0.0))
                .sum();
        }
    }
    out
}

/// `Aᵀ`.
pub fn transpose(a: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (j, _) in a.iter().enumerate() {
        for (i, v) in out.iter_mut().enumerate() {
            if let (Some(slot), Some(x)) = (v.get_mut(j), a.get(j).and_then(|r| r.get(i))) {
                *slot = *x;
            }
        }
    }
    out
}

/// The rotation turning unit vector `n1` onto `n2` about their common normal
/// (OpenFOAM's `rotationTensor`), as rows.
pub fn rotation_tensor(n1: Vec3, n2: Vec3) -> [[f64; 3]; 3] {
    let s = n1.dot(n2);
    let n3 = n1.cross(n2);
    let mag_sqr = n3.dot(n3);
    let mut t = [[0.0; 3]; 3];
    for (i, row) in t.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            let identity = if i == j { s } else { 0.0 };
            if mag_sqr > 1e-15 {
                *v = identity
                    + (1.0 - s) * (n3[i] * n3[j]) / mag_sqr
                    + (n2[i] * n1[j] - n1[i] * n2[j]);
            } else {
                *v = if i == j { sign_of(s) } else { 0.0 };
            }
        }
    }
    t
}

fn sign_of(v: f64) -> f64 {
    if v >= 0.0 { 1.0 } else { -1.0 }
}

/// `T & v`.
pub fn transform(t: &[[f64; 3]; 3], v: Vec3) -> Vec3 {
    let row = |r: &[f64; 3]| r[0] * v.x + r[1] * v.y + r[2] * v.z;
    Vec3::new(row(&t[0]), row(&t[1]), row(&t[2]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_core::Aabb;
    use vortia_mesh::blocks::structured_box_raw;

    #[test]
    fn a_skewed_boundary_face_measures_its_normal_distance() {
        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let mut raw = structured_box_raw(bounds, [1, 1, 1]).unwrap();
        // Shear the cell: x grows with y, so the centre sits off the normal
        // through the centre of the yMin face.
        for p in &mut raw.points {
            p.x += p.y;
        }
        let mesh = PolyMesh::from_raw(raw).unwrap();
        let fv = FvGeometry::new(&mesh);
        let y_min = mesh.patch("yMin").unwrap();
        for f in y_min.faces() {
            assert!(
                (fv.delta_coeffs[f] - 2.0).abs() < 1e-12,
                "{}",
                fv.delta_coeffs[f]
            );
            assert!((fv.non_orth_delta_coeffs[f] - 2.0).abs() < 1e-12);
        }
    }
}
