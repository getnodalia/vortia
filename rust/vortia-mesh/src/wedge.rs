//! A planar 2D mesh read as axisymmetric: the one-cell slab an importer writes (flat front and
//! back, `empty`) is turned about the x axis into the thin wedge the solvers and the post
//! processing read, with `wedge` front and back. Fluent's 2D axisymmetric cases are planar
//! meshes with the axis at `y = 0`, so without this they would run as planar flow.

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FaceList, RawPatch, RawPolyMesh};

use crate::error::{MeshError, Result};

/// The largest wedge angle the post processing accepts, in degrees.
pub const MAX_ANGLE: f64 = 5.0;

fn invalid<T>(text: impl Into<String>) -> Result<T> {
    Err(MeshError::Invalid(text.into()))
}

/// Turns the slab `mesh` into a wedge of `angle` degrees about the x axis.
///
/// The slab must have its points on exactly two z planes and lie at `y >= 0`; faces left with
/// no area (those lying on the axis) are removed, with their patch when nothing else is in it.
pub fn to_wedge(mesh: &RawPolyMesh, angle: f64) -> Result<RawPolyMesh> {
    if !(angle > 0.0 && angle <= MAX_ANGLE) {
        return invalid(format!(
            "the wedge angle is above 0 and at most {MAX_ANGLE} degrees, not {angle}"
        ));
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut bottom, mut top) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in &mesh.points {
        lo = lo.min(p.z);
        hi = hi.max(p.z);
        bottom = bottom.min(p.y);
        top = top.max(p.y);
    }
    if !(hi > lo && top > bottom) {
        return invalid("the mesh is not a 2D slab with a depth in z and a height in y");
    }
    let tolerance = 1.0e-7 * (top - bottom);
    if bottom < -tolerance {
        return invalid(format!(
            "the mesh reaches y = {bottom}; an axisymmetric mesh lies at y >= 0 with its axis at y = 0"
        ));
    }
    let mid = 0.5 * (lo + hi);
    let (sin, cos) = (0.5 * angle).to_radians().sin_cos();

    // New points; the two points of a pair on the axis become one.
    let mut points: Vec<Vec3> = Vec::with_capacity(mesh.points.len());
    let mut renumber = Vec::with_capacity(mesh.points.len());
    let mut on_axis: std::collections::HashMap<(u64, u64), usize> = Default::default();
    let mut side = Vec::with_capacity(mesh.points.len());
    for p in &mesh.points {
        let front = p.z > mid;
        if (p.z - if front { hi } else { lo }).abs() > 1.0e-6 * (hi - lo) {
            return invalid(
                "the mesh has points between its two z planes: it is not one cell deep",
            );
        }
        side.push(front);
        let new = if p.y <= tolerance {
            // Positions on the axis are matched on a grid far finer than any cell.
            let key = ((p.x / tolerance).round().to_bits(), 0);
            *on_axis.entry(key).or_insert_with(|| {
                points.push(Vec3::new(p.x, 0.0, 0.0));
                points.len() - 1
            })
        } else {
            let z = p.y * sin;
            points.push(Vec3::new(p.x, p.y * cos, if front { z } else { -z }));
            points.len() - 1
        };
        renumber.push(new);
    }

    // Faces with their repeated points removed; `None` for those left without an area.
    let n_internal = mesh.neighbour.len();
    let face_of = |i: usize| -> Option<Vec<usize>> {
        let mut out: Vec<usize> = Vec::new();
        for &p in mesh
            .faces
            .points
            .get(*mesh.faces.offsets.get(i)?..*mesh.faces.offsets.get(i + 1)?)?
        {
            let n = *renumber.get(p)?;
            if out.last() != Some(&n) {
                out.push(n);
            }
        }
        if out.len() > 1 && out.first() == out.last() {
            out.pop();
        }
        (out.len() >= 3).then_some(out)
    };

    let mut faces = FaceList {
        offsets: vec![0],
        points: Vec::new(),
    };
    let mut owner = Vec::new();
    let mut neighbour = Vec::new();
    let push = |faces: &mut FaceList, f: &[usize]| {
        faces.points.extend_from_slice(f);
        faces.offsets.push(faces.points.len());
    };
    for i in 0..n_internal {
        let Some(f) = face_of(i) else {
            return invalid(format!(
                "internal face {i} has no area once turned about the axis"
            ));
        };
        push(&mut faces, &f);
        owner.push(
            *mesh
                .owner
                .get(i)
                .ok_or_else(|| MeshError::Invalid("a face has no owner".into()))?,
        );
        neighbour.push(
            *mesh
                .neighbour
                .get(i)
                .ok_or_else(|| MeshError::Invalid("a face has no neighbour".into()))?,
        );
    }

    let mut patches = Vec::new();
    let mut add = |faces: &mut FaceList,
                   owner: &mut Vec<usize>,
                   name: String,
                   kind: String,
                   groups: Vec<String>,
                   dict: Dictionary,
                   list: Vec<(Vec<usize>, usize)>| {
        if list.is_empty() {
            return;
        }
        patches.push(RawPatch {
            name,
            kind,
            start_face: owner.len(),
            n_faces: list.len(),
            groups,
            dict,
        });
        for (f, o) in list {
            push(faces, &f);
            owner.push(o);
        }
    };
    let mut wedges: [Vec<(Vec<usize>, usize)>; 2] = Default::default();
    let mut slabs = 0;
    for patch in &mesh.patches {
        let range = patch.start_face..patch.start_face + patch.n_faces;
        let mut kept = Vec::new();
        for i in range {
            let o = *mesh
                .owner
                .get(i)
                .ok_or_else(|| MeshError::Invalid("a face has no owner".into()))?;
            let Some(f) = face_of(i) else { continue };
            if patch.kind == "empty" {
                let first = mesh
                    .faces
                    .offsets
                    .get(i)
                    .and_then(|&s| mesh.faces.points.get(s));
                let front = first.and_then(|&p| side.get(p)).copied().unwrap_or(false);
                let [back, top] = &mut wedges;
                if front { top } else { back }.push((f, o));
            } else {
                kept.push((f, o));
            }
        }
        if patch.kind == "empty" {
            slabs += 1;
        } else {
            add(
                &mut faces,
                &mut owner,
                patch.name.clone(),
                patch.kind.clone(),
                patch.groups.clone(),
                patch.dict.clone(),
                kept,
            );
        }
    }
    let [back, front] = wedges;
    if slabs == 0 || back.len() != front.len() || back.is_empty() {
        return invalid(
            "the mesh has no matching front and back `empty` faces to turn into a wedge",
        );
    }
    for (name, list) in [("wedgeFront", front), ("wedgeBack", back)] {
        add(
            &mut faces,
            &mut owner,
            name.into(),
            "wedge".into(),
            Vec::new(),
            Dictionary::default(),
            list,
        );
    }

    Ok(RawPolyMesh {
        points,
        faces,
        owner,
        neighbour,
        patches,
        cell_zones: mesh.cell_zones.clone(),
        face_zones: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polymesh::PolyMesh;

    /// A slab of two stacked unit cells on the axis, 0 <= x <= 2, 0 <= y <= 2.
    fn slab() -> RawPolyMesh {
        let text = "FoamFile { version 2.0; format ascii; class dictionary; object blockMeshDict; }\n\
             scale 1;\n\
             vertices ((0 0 0) (2 0 0) (2 2 0) (0 2 0) (0 0 0.1) (2 0 0.1) (2 2 0.1) (0 2 0.1));\n\
             blocks (hex (0 1 2 3 4 5 6 7) (2 2 1) simpleGrading (1 1 1));\n\
             boundary (\n\
               axis { type symmetryPlane; faces ((0 1 5 4)); }\n\
               top { type wall; faces ((3 7 6 2)); }\n\
               inlet { type patch; faces ((0 4 7 3)); }\n\
               outlet { type patch; faces ((2 6 5 1)); }\n\
               frontAndBack { type empty; faces ((0 3 2 1) (4 5 6 7)); }\n\
             );\n";
        let file = vortia_foamfile::FoamFile::from_bytes("blockMeshDict", text.as_bytes().to_vec());
        let (_, dict) = file.dictionary().unwrap();
        crate::blockmesh::block_mesh(&dict).unwrap()
    }

    #[test]
    fn a_slab_becomes_a_wedge_of_the_right_volume() {
        let wedge = to_wedge(&slab(), 5.0).unwrap();
        let names: Vec<&str> = wedge.patches.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"wedgeFront") && names.contains(&"wedgeBack"));
        assert!(!names.contains(&"axis"), "faces on the axis have no area");
        let mesh = PolyMesh::from_raw(wedge).unwrap();
        let volume = crate::geometry::MeshGeometry::compute(&mesh).total_volume();
        // A sector of radius 2 (straight chord) swept along a length of 2.
        let exact = 0.5 * 4.0 * 5.0_f64.to_radians().sin() * 2.0;
        assert!((volume - exact).abs() < 1.0e-9, "{volume} != {exact}");
        assert!(
            crate::check::check(&mesh, &crate::geometry::MeshGeometry::compute(&mesh))
                .failed_checks()
                .is_empty()
        );
    }

    #[test]
    fn bad_angles_and_meshes_below_the_axis_are_refused() {
        assert!(to_wedge(&slab(), 0.0).is_err());
        assert!(to_wedge(&slab(), 30.0).is_err());
        let mut low = slab();
        for p in &mut low.points {
            p.y -= 1.0;
        }
        assert!(to_wedge(&low, 2.0).is_err());
    }
}
