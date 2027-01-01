// SPDX-License-Identifier: MIT OR Apache-2.0
//! A mesh with a part that turns in time against the rest, as the blades of a stirred tank past its
//! baffles.
//!
//! `constant/dynamicMeshDict` says which cells turn and how fast
//! ([`TurningZone::read_moving`]), and a pair of `cyclicAMI` patches is the seam where they slide.
//! Every step puts the part where it is at the end of it and joins the seam again, face to face
//! ([`PolyMesh::join_periodic`]), so the step must turn it a whole number of faces of the seam. What
//! leaves one side is then exactly what enters the other, at the price of a time step that cannot
//! be any.
//!
//! The velocity is that seen by who stands still, everywhere, and a flux is relative to the cells it
//! goes between ([`Frames`]). The cells of the part keep their shape, so nothing else in the
//! equations knows that they move.

use std::f64::consts::TAU;

use vortia_core::Vec3;
use vortia_fields::{TurningZone, VectorField};
use vortia_foamfile::RawPolyMesh;
use vortia_fv::FvGeometry;
use vortia_mesh::periodic::Axis;
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::Case;
use crate::control::RunControl;
use crate::error::{Result, SolverError};
use crate::frames::{Frames, MOVING_FILE};

/// How far from a whole number of faces the part may be, for what the decimals of a time in a
/// file leave. It is then put on the whole number.
const OFF: f64 = 0.1;

fn setup(what: impl std::fmt::Display) -> SolverError {
    SolverError::Setup(format!("{MOVING_FILE}: {what}"))
}

/// A mesh with everything that depends on where its cells are.
pub(crate) struct Place {
    pub(crate) mesh: PolyMesh,
    pub(crate) fv: FvGeometry,
    pub(crate) frames: Option<Frames>,
}

/// The part that turns, and the mesh with it where the case's files have it.
pub(crate) struct Sliding {
    zone: TurningZone,
    rest: PolyMesh,
    points: Vec<usize>,
    axis: Axis,
    /// In rad/s, along the axis.
    speed: f64,
    /// The faces of the seam once around.
    around: f64,
}

impl Sliding {
    /// That of the case, if its mesh moves.
    pub(crate) fn read(case: &Case, run: &RunControl) -> Result<Option<Self>> {
        let rest = PolyMesh::read_case(&case.dir)?;
        let Some(zone) = TurningZone::read_moving(&case.dir, &rest)? else {
            return Ok(None);
        };
        let speed = zone.turn.omega.norm();
        if speed == 0.0 {
            return Ok(None);
        }
        if !TurningZone::read_all(&case.dir, &rest)?.is_empty() {
            return Err(setup(
                "the mesh cannot move and have the zones of constant/MRFProperties at once",
            ));
        }
        if rest.patches().iter().any(|p| p.kind == PatchKind::Cyclic) {
            return Err(setup("a mesh that moves cannot have periodic sides yet"));
        }
        let axis = Axis {
            along: zone.turn.omega / speed,
            centre: zone.turn.origin,
        };
        let geometry = vortia_mesh::MeshGeometry::compute(&rest);
        let Some(around) = rest.faces_around(axis, &geometry) else {
            return Err(setup(
                "the mesh has no pair of cyclicAMI patches where the part that turns ends",
            ));
        };
        let out = Self {
            points: rest.points_of(&zone.cells)?,
            zone,
            rest,
            axis,
            speed,
            around: around as f64,
        };
        let step = out.faces(run.delta_t);
        let drift = (step - step.round()).abs() * run.n_steps.max(1) as f64;
        if run.adjust.is_some() || step.round() < 1.0 || drift > 0.5 * OFF {
            return Err(setup(format!(
                "every step must turn the part a whole number of the {around} faces around it: \
                 use a fixed deltaT, {:e} s or a multiple of it",
                TAU / (out.speed * out.around)
            )));
        }
        Ok(Some(out))
    }

    /// How many faces of the seam it turns in `time`.
    fn faces(&self, time: f64) -> f64 {
        self.speed * time * self.around / TAU
    }

    /// Everything where it is at `time`.
    pub(crate) fn at(&self, time: f64, u: &VectorField) -> Result<Place> {
        let faces = self.faces(time);
        let whole = faces.round();
        if (faces - whole).abs() > OFF {
            return Err(setup(format!(
                "at the time {time} the part has not turned a whole number of the {} faces around it",
                self.around
            )));
        }
        let angle = (whole % self.around) * TAU / self.around;
        let mesh = self.rest.turned(&self.points, self.axis, angle);
        let mesh = mesh.join_periodic()?;
        let fv = FvGeometry::new(&mesh);
        let frames = Some(Frames::moving(&self.zone, u, &mesh, &fv)?);
        Ok(Place { mesh, fv, frames })
    }

    /// Writes where the points are in the time `name`, for who reads the results.
    pub(crate) fn write(&self, place: &Place, case: &Case, name: &str) -> Result<()> {
        let points: &[Vec3] = place.mesh.file_mesh().points();
        let dir = case.dir.join(name).join("polyMesh");
        Ok(RawPolyMesh::write_points(dir, points)?)
    }
}
