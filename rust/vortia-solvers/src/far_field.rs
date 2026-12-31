// SPDX-License-Identifier: MIT OR Apache-2.0
//! The edge of an open flow around a body: `freestreamPressure` and `freestreamVelocity`.
//!
//! Both are mixtures of the free stream's value and a zero gradient, weighed by how much the
//! flow comes in through the face: with `c` the cosine between the velocity on the face and the
//! outward normal, the velocity takes `½ − ½ c` of its own value and a subsonic pressure
//! `½ + ½ c`, so that one is held where the other is let go. A supersonic stream holds the
//! pressure where it comes in instead.

use vortia_core::Vec3;
use vortia_fields::{ScalarField, VectorField};
use vortia_fv::{Boundary, FvGeometry, ScalarBc, VectorBc, VectorBoundary};
use vortia_mesh::PolyMesh;

use crate::error::{Result, SolverError};

pub(crate) const PRESSURE_KIND: &str = "freestreamPressure";
pub(crate) const VELOCITY_KIND: &str = "freestreamVelocity";

/// The patches of `p` and `U` with a free stream outside.
pub(crate) struct FreeStream {
    velocity: Vec<usize>,
    /// Patch index, and whether the stream is supersonic.
    pressure: Vec<(usize, bool)>,
}

impl FreeStream {
    pub(crate) fn read(p: &ScalarField, u: &VectorField, mesh: &PolyMesh) -> Result<Self> {
        let (mut velocity, mut pressure) = (Vec::new(), Vec::new());
        for (i, patch) in mesh.patches().iter().enumerate() {
            if u.patch_field(patch)
                .is_some_and(|f| f.kind == VELOCITY_KIND)
            {
                velocity.push(i);
            }
            let Some(field) = p.patch_field(patch).filter(|f| f.kind == PRESSURE_KIND) else {
                continue;
            };
            if field.settings.word("U").is_some_and(|w| w != "U") {
                return Err(SolverError::Setup(format!(
                    "p: {PRESSURE_KIND} on '{}' with another U is not supported yet",
                    patch.name
                )));
            }
            let supersonic = matches!(
                field.settings.word("supersonic"),
                Some("true" | "yes" | "on")
            );
            pressure.push((i, supersonic));
        }
        Ok(Self { velocity, pressure })
    }

    /// Weighs both conditions with the velocity now on the boundary.
    pub(crate) fn update(
        &self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        p: &mut Boundary,
        u: &mut VectorBoundary,
        u_b: &[Option<Vec3>],
    ) {
        for &index in &self.velocity {
            if let (Some(patch), Some(VectorBc::Mixed { mask, .. })) =
                (mesh.patches().get(index), u.conditions.get_mut(index))
            {
                for (slot, f) in mask.iter_mut().zip(patch.faces()) {
                    if let Some(c) = outward(mesh, fv, u_b, f) {
                        let held = 0.5 - 0.5 * c;
                        *slot = Vec3::new(held, held, held);
                    }
                }
            }
        }
        for &(index, supersonic) in &self.pressure {
            if let (Some(patch), Some(ScalarBc::Mixed { fraction, .. })) =
                (mesh.patches().get(index), p.conditions.get_mut(index))
            {
                for (slot, f) in fraction.iter_mut().zip(patch.faces()) {
                    if let Some(c) = outward(mesh, fv, u_b, f) {
                        *slot = 0.5 + if supersonic { -0.5 } else { 0.5 } * c;
                    }
                }
            }
        }
    }
}

/// The cosine between the velocity on face `f` and its outward normal; none in still gas.
fn outward(mesh: &PolyMesh, fv: &FvGeometry, u_b: &[Option<Vec3>], f: usize) -> Option<f64> {
    let u = (*u_b.get(f.checked_sub(mesh.n_internal_faces())?)?)?;
    let size = u.norm() * fv.mag_sf.get(f).copied()?;
    (size > 0.0).then(|| {
        (u.dot(fv.geo.face_areas.get(f).copied().unwrap_or_default()) / size).clamp(-1.0, 1.0)
    })
}
