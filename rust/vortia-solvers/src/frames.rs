// SPDX-License-Identifier: MIT OR Apache-2.0
//! Parts of a mesh whose equations are written in a frame that turns with a rotor.
//!
//! The flow around a turning part changes with time for who stands still, but, often enough, not
//! for who turns with it. In the cells of such a zone the momentum equation is that of the turning
//! frame, written with the velocity `U` seen by who stands still (so that nothing is to be changed
//! where the zone ends): what is carried through a face is carried by the flux relative to it,
//! `(U - Ω×r)·S`, and there is one more acceleration, `Ω×U`. The walls inside the zone turn with
//! it. The rotor stays where it was drawn, so with fixed parts around it that are not round the
//! answer is that of this position of it, the usual approximation of a "frozen rotor".
//!
//! `constant/MRFProperties` gives the zones ([`TurningZone`]).
//!
//! A zone whose cells really move ([`crate::sliding`]) has the same relative flux and the same
//! walls, and no further acceleration: what its cells see change is already the change in time.

use vortia_core::Vec3;
use vortia_fields::{MOVING_WALL, TurningZone, VectorField};
use vortia_fv::{FvGeometry, VectorBc, VectorBoundary, VectorMatrix};
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::Case;
use crate::error::{Result, SolverError};

const FILE: &str = "constant/MRFProperties";
pub(crate) const MOVING_FILE: &str = "constant/dynamicMeshDict";

/// How much of the speed of the frame may cross the edge of its zone, or a wall in it that stands
/// still, on average over its faces. Nothing does when they are round about the axis.
const NOT_ROUND: f64 = 0.05;

fn setup(what: impl std::fmt::Display) -> SolverError {
    SolverError::Setup(format!("{FILE}: {what}"))
}

/// Whether the zones stay where they were drawn, or their cells move.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Frozen,
    Moving,
}

/// The turning zones of a case.
pub(crate) struct Frames {
    kind: Kind,
    /// `Ω` in each cell that is in a zone.
    cells: Vec<(usize, Vec3)>,
    /// What the frame's own movement carries through each face, for the faces of a zone.
    carried: Vec<(usize, f64)>,
    /// The boundary faces that turn, in order.
    turning: Vec<Turning>,
    /// The patches those are of.
    patches: Vec<usize>,
}

struct Turning {
    face: usize,
    velocity: Vec3,
    /// The velocity the wall would have at the centre of the face's cell.
    beside: Vec3,
}

impl Frames {
    /// The case's, when it has any that turn.
    pub(crate) fn read(case: &Case, mesh: &PolyMesh, fv: &FvGeometry) -> Result<Option<Self>> {
        let zones = TurningZone::read_all(&case.dir, mesh)?;
        if zones.is_empty() {
            return Ok(None);
        }
        Self::of(&zones, Kind::Frozen, mesh, fv).map(Some)
    }

    /// That of a zone whose cells move, where they are now. Its walls that move with it are those
    /// `u` says do.
    pub(crate) fn moving(
        zone: &TurningZone,
        u: &VectorField,
        mesh: &PolyMesh,
        fv: &FvGeometry,
    ) -> Result<Self> {
        let zone = zone.clone().with_walls_of(u, mesh);
        Self::of(&[zone], Kind::Moving, mesh, fv)
    }

    fn of(zones: &[TurningZone], kind: Kind, mesh: &PolyMesh, fv: &FvGeometry) -> Result<Self> {
        let mut of_cell: Vec<Option<usize>> = vec![None; mesh.n_cells()];
        for (i, zone) in zones.iter().enumerate() {
            for &c in &zone.cells {
                if let Some(z) = of_cell.get_mut(c) {
                    *z = Some(i);
                }
            }
        }
        let zone_of = |c: Option<&usize>| c.and_then(|&c| of_cell.get(c).copied().flatten());
        let cells = (of_cell.iter().enumerate())
            .filter(|_| kind == Kind::Frozen)
            .filter_map(|(c, z)| Some((c, zones.get((*z)?)?.turn.omega)))
            .collect();
        let mut out = Self {
            kind,
            cells,
            carried: Vec::new(),
            turning: Vec::new(),
            patches: Vec::new(),
        };
        // What crosses the edges of each zone, and what would if they faced the way it moves.
        let mut edges = vec![(0.0, 0.0); zones.len()];
        let mut carry = |i: usize, f: usize, edge: bool, carried: &mut Vec<(usize, f64)>| {
            let (Some(zone), Some(&at), Some(&s)) = (
                zones.get(i),
                fv.geo.face_centres.get(f),
                fv.geo.face_areas.get(f),
            ) else {
                return;
            };
            let v = zone.velocity(at);
            let through = v.dot(s);
            if edge && let Some((crossed, most)) = edges.get_mut(i) {
                *crossed += through.abs();
                *most += v.norm() * s.norm();
            }
            carried.push((f, through));
        };
        for f in 0..mesh.n_internal_faces() {
            let (a, b) = (
                zone_of(mesh.owner().get(f)),
                zone_of(mesh.neighbour().get(f)),
            );
            match (a, b) {
                (Some(a), Some(b)) if a != b => {
                    return Err(setup("two of its zones touch each other"));
                }
                (Some(i), other) | (other, Some(i)) => {
                    carry(i, f, other.is_none(), &mut out.carried);
                }
                (None, None) => {}
            }
        }
        for (p, patch) in mesh.patches().iter().enumerate() {
            if patch.kind == PatchKind::Empty {
                continue;
            }
            for f in patch.faces() {
                let Some(i) = zone_of(mesh.owner().get(f)) else {
                    continue;
                };
                let Some(zone) = zones.get(i) else { continue };
                if patch.kind == PatchKind::Wedge {
                    return Err(setup(
                        "a zone that reaches the sides of a wedge is not supported",
                    ));
                }
                if zone.turns(patch) {
                    let at = |v: Option<&Vec3>| zone.velocity(v.copied().unwrap_or_default());
                    let cell = mesh
                        .owner()
                        .get(f)
                        .and_then(|&c| fv.geo.cell_centres.get(c));
                    out.turning.push(Turning {
                        face: f,
                        velocity: at(fv.geo.face_centres.get(f)),
                        beside: at(cell),
                    });
                    if out.patches.last() != Some(&p) {
                        out.patches.push(p);
                    }
                } else {
                    carry(i, f, patch.kind == PatchKind::Wall, &mut out.carried);
                }
            }
        }
        for (zone, (crossed, most)) in zones.iter().zip(edges) {
            if crossed > NOT_ROUND * most {
                if kind == Kind::Moving {
                    return Err(SolverError::Setup(format!(
                        "{MOVING_FILE}: {}: the edge of the part that turns, or a wall in it that stands \
                         still, is not round about its axis; the U of a wall that turns must be \
                         {MOVING_WALL}",
                        zone.name
                    )));
                }
                return Err(setup(format!(
                    "{}: the edge of the zone, or a wall in it that stands still, is not round \
                     about its axis; list a wall in nonRotatingPatches only if it is",
                    zone.name
                )));
            }
        }
        Ok(out)
    }

    /// Sets the walls that turn going and makes the first flux the relative one, which that of a
    /// run resumed from `start` is already.
    pub(crate) fn start(
        &self,
        mesh: &PolyMesh,
        start: &std::path::Path,
        u: &mut VectorBoundary,
        phi: &mut [f64],
    ) -> Result<()> {
        self.turn_walls(mesh, u)?;
        if !(start.join("phi").is_file() || start.join("phi.gz").is_file()) {
            self.make_relative(phi);
        }
        Ok(())
    }

    /// Gives the walls that turn their velocity.
    pub(crate) fn turn_walls(&self, mesh: &PolyMesh, u: &mut VectorBoundary) -> Result<()> {
        for &p in &self.patches {
            let (Some(patch), Some(bc)) = (mesh.patches().get(p), u.conditions.get_mut(p)) else {
                continue;
            };
            let VectorBc::FixedValue(values) = bc else {
                // A wall without friction has no velocity of its own to give.
                if matches!(bc, VectorBc::Slip { .. }) {
                    continue;
                }
                return Err(setup(format!(
                    "the wall '{}' turns, so its U must be noSlip or fixedValue",
                    patch.name
                )));
            };
            let from = self.turning.partition_point(|t| t.face < patch.start);
            for t in self.turning.iter().skip(from) {
                if !patch.faces().contains(&t.face) {
                    break;
                }
                if let Some(value) = values.get_mut(t.face - patch.start) {
                    *value = t.velocity;
                }
            }
        }
        Ok(())
    }

    /// What a wall face that turns moves at where its cell is, for its friction.
    pub(crate) fn beside(&self, face: usize) -> Option<Vec3> {
        let i = self.turning.binary_search_by_key(&face, |t| t.face).ok()?;
        self.turning.get(i).map(|t| t.beside)
    }

    /// Puts the acceleration of the frame in the momentum equation.
    pub(crate) fn push(&self, eqn: &mut VectorMatrix, fv: &FvGeometry, u: &[Vec3]) {
        for &(c, omega) in &self.cells {
            if let (Some(s), Some(&u), Some(&v)) =
                (eqn.source.get_mut(c), u.get(c), fv.volumes().get(c))
            {
                *s = *s - omega.cross(u) * v;
            }
        }
    }

    /// Takes from a flux what the frame carries: what is left is what crosses the turning faces.
    pub(crate) fn make_relative(&self, phi: &mut [f64]) {
        for &(f, carried) in &self.carried {
            if let Some(phi) = phi.get_mut(f) {
                *phi -= carried;
            }
        }
        for t in &self.turning {
            if let Some(phi) = phi.get_mut(t.face) {
                *phi = 0.0;
            }
        }
    }

    /// Writes the velocity of the walls that turn in the field, for who reads it later.
    pub(crate) fn store(&self, mesh: &PolyMesh, field: &mut VectorField, values: &[Option<Vec3>]) {
        // One that moves goes on saying that it does.
        field.store_patch_values(mesh, &[MOVING_WALL], values);
        if self.kind == Kind::Moving {
            return;
        }
        for patch in self.patches.iter().filter_map(|&p| mesh.patches().get(p)) {
            field.hold_patch_values(mesh, patch, values);
        }
    }
}
