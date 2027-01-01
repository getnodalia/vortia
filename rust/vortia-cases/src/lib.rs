//! Starting a case: what the Home page's "New" does.
//!
//! A case is chosen by its geometry (a box channel, a cavity, a flat plate, a planar nozzle or an
//! axisymmetric nozzle) and a handful of numbers. [`create`] writes the whole
//! folder in OpenFOAM's layout: `system/blockMeshDict`, the mesh made from it
//! by the engine's own `blockMesh`, the initial fields and the settings, so the
//! case opens and runs at once and every file stays editable by hand or by
//! OpenFOAM.
//!
//! The block meshes are generated here, not by an external mesher.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::indexing_slicing
)]

mod airfoil;
mod body;
mod cavity;
mod channel;
mod drawn;
mod duct;
mod enclosure;
mod error;
mod files;
mod fluent;
mod heating;
mod impeller;
mod import;
mod inside;
mod jet;
mod nozzle;
mod plate;
mod profile;
mod revolved;
mod rings;
mod stirred;
mod transonic;
mod tube_bank;

use std::path::Path;

pub use airfoil::{Airfoil, AirfoilModel};
pub use body::{BODY_PATCH, Body, BodyModel};
pub use cavity::Cavity;
pub use channel::Channel;
pub use drawn::{Drawn, Physics};
pub use duct::{Duct, DuctSection, DuctWall, EddyModel};
pub use enclosure::{Enclosure, EnclosureShape};
pub use error::{CaseError, Result};
pub use fluent::{
    FluentBoundary, FluentCase, FluentOptions, FluentTurbulence, SpaceOrder, WallHeat,
    create_from_fluent,
};
pub use heating::{Heating, material_names};
pub use impeller::{CASING, Casing, Impeller, WHEEL};
pub use import::{MeshModel, create_from_mesh, create_mesh_case};
pub use inside::{EDGE as PIECE_EDGE, Inside, Opening, Passages, Piece, Stream};
pub use jet::Jet;
pub use nozzle::{Nozzle, NozzleKind};
pub use plate::Plate;
pub use profile::Profile;
pub use revolved::{QuasiOneD, Revolved};
pub use stirred::{BAFFLES, Moving, ROTOR, StirredTank, TANK, Whole};
pub use transonic::{FreeStream, GasModel, TransonicAirfoil};
pub use tube_bank::{InTime, TUBE_BANK_START, TubeArrangement, TubeBank, TubeWall};
pub use unsteady::{FORCE_RECORD, Unsteady};

/// The most cells a new case may have: the same ceiling the Qt application
/// puts on a block mesh.
pub const MAX_CELLS: u64 = 2_000_000;

/// What a case is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    /// A straight 2D channel: laminar incompressible flow from left to right.
    Channel(Channel),
    /// A converging-diverging nozzle: compressible flow, k-ω SST.
    Nozzle(Nozzle),
    /// A lid-driven square cavity: laminar incompressible flow, closed on every side.
    Cavity(Cavity),
    /// A flat plate in a uniform stream: a laminar boundary layer, steady and incompressible.
    Plate(Plate),
    /// A jet from an orifice into the open atmosphere: compressible flow, k-ω SST.
    Jet(Jet),
    /// A region drawn as a closed sketch with named edges: laminar incompressible flow.
    Drawn(Drawn),
    /// A NACA 4-digit airfoil at an angle of attack: turbulent incompressible flow on a C-grid.
    Airfoil(Airfoil),
    /// An airfoil near the speed of sound: compressible flow, inviscid or turbulent, on the same
    /// C-grid.
    TransonicAirfoil(TransonicAirfoil),
    /// A closed surface (a sphere, a car, a wing) in a wind tunnel, meshed by octree refinement.
    Body(Body),
    /// The half section of a body of revolution (a rocket nozzle), drawn with an `axis` edge:
    /// inviscid compressible flow from a total pressure, on a wedge.
    Revolved(Revolved),
    /// A closed room with a hot and a cold wall: natural convection, laminar and steady.
    Enclosure(Enclosure),
    /// A pipe or a channel whose wall heats or cools the flow: incompressible, laminar or k-ω SST.
    Duct(Duct),
    /// One period of the flow across a bank of tubes that heat or cool it: incompressible, laminar
    /// or k-ω SST, with the mean speed held and no inlet.
    TubeBank(TubeBank),
    /// A tank stirred by blades that turn, seen from above: incompressible and steady, laminar or
    /// k-ω SST, in a frame that turns with them.
    StirredTank(StirredTank),
    /// The wheel of a centrifugal fan or pump, alone or in its casing: incompressible and steady, in
    /// a frame that turns with it.
    Impeller(Impeller),
    /// The inside of a part with named inlets, outlets and walls: incompressible, laminar or k-ω
    /// SST, each inlet with its own speed, temperature and turbulence.
    Inside(Inside),
}

impl Geometry {
    /// What the case is called in a list.
    pub fn title(&self) -> &'static str {
        match self {
            Geometry::Channel(_) => "Channel",
            Geometry::Nozzle(n) => n.kind.title(),
            Geometry::Cavity(_) => "Cavity",
            Geometry::Plate(_) => "Flat plate",
            Geometry::Jet(_) => "Jet into the atmosphere",
            Geometry::Drawn(_) => "Drawn region",
            Geometry::Airfoil(_) => "Airfoil",
            Geometry::TransonicAirfoil(_) => "Compressible airfoil",
            Geometry::Body(_) => "Flow around a body",
            Geometry::Revolved(_) => "Axisymmetric compressible region",
            Geometry::Enclosure(_) => "Heated enclosure",
            Geometry::Duct(d) => match d.section {
                DuctSection::Pipe => "Heated pipe",
                DuctSection::Channel => "Heated channel",
            },
            Geometry::TubeBank(_) => "Tube bank",
            Geometry::StirredTank(_) => "Stirred tank",
            Geometry::Impeller(_) => "Centrifugal fan or pump",
            Geometry::Inside(_) => "Flow inside a part",
        }
    }

    /// The length, mm, of the edges a drawn curve is cut into when they are
    /// shorter than the cells asked for. Cells above that size do not make
    /// the curve coarser, so meshes above it are not one series: their error
    /// does not fall as a mesh study takes it to.
    pub fn finer_curve(&self) -> Option<f64> {
        match self {
            Geometry::Drawn(d) => drawn::finer_curve(&d.sketch, d.cell_size),
            Geometry::Revolved(r) => drawn::finer_curve(&r.sketch, r.cell_size),
            Geometry::Enclosure(e) => match &e.shape {
                EnclosureShape::Drawn(d) => drawn::finer_curve(&d.sketch, d.cell_size),
                EnclosureShape::Rectangle { .. } => None,
            },
            _ => None,
        }
    }
}

/// What [`create`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub cells: usize,
    pub points: usize,
    /// The cells of the solid written beside the fluid (0 when the case has none).
    pub solid_cells: usize,
    /// The wall faces left without thin layers, because not even thinner ones fit there.
    pub bare_faces: usize,
    /// The solver the case's `controlDict` names.
    pub application: &'static str,
}

/// Writes a new case into `dir`, which must not exist or must be empty.
pub fn create(dir: &Path, geometry: &Geometry) -> Result<Created> {
    if dir.exists() && !files::is_empty_dir(dir) {
        return Err(CaseError::Invalid(format!(
            "'{}' already exists and is not empty",
            dir.display()
        )));
    }
    let mut bare_faces = 0;
    let set = match geometry {
        Geometry::Channel(c) => c.files()?,
        Geometry::Nozzle(n) => n.files()?,
        Geometry::Cavity(c) => c.files()?,
        Geometry::Plate(p) => p.files()?,
        Geometry::Jet(j) => j.files()?,
        Geometry::Drawn(d) => d.files()?,
        Geometry::Airfoil(a) => a.files()?,
        Geometry::TransonicAirfoil(a) => a.files()?,
        Geometry::Body(b) => b.files()?,
        Geometry::Revolved(r) => r.files()?,
        Geometry::Enclosure(e) => e.files()?,
        Geometry::Duct(d) => d.files()?,
        Geometry::TubeBank(b) => b.files()?,
        Geometry::StirredTank(t) => t.files()?,
        Geometry::Impeller(i) => i.files()?,
        Geometry::Inside(i) => {
            let (set, meshed) = i.files()?;
            bare_faces = meshed.layering.bare;
            set
        }
    };
    files::write_all(dir, &set.files)?;
    let mesh = match &set.raw_mesh {
        Some(raw) => files::write_raw(dir, raw)?,
        None => files::mesh(dir, &set.block_mesh_dict)?,
    };
    let solid_cells = match &set.solid_mesh {
        Some(raw) => files::write_solid(dir, raw)?.cells,
        None => 0,
    };
    Ok(Created {
        cells: mesh.cells,
        points: mesh.points,
        solid_cells,
        bare_faces,
        application: set.application,
    })
}

/// A finite, positive size no larger than `limit`.
pub(crate) fn size(name: &str, value: f64, limit: f64) -> Result<f64> {
    if value.is_finite() && value > 0.0 && value <= limit {
        Ok(value)
    } else {
        Err(CaseError::Invalid(format!(
            "{name} must be a positive number up to {limit}, not {value}"
        )))
    }
}

/// A count between `min` and `max`.
pub(crate) fn count(name: &str, value: usize, min: usize, max: usize) -> Result<usize> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(CaseError::Invalid(format!(
            "{name} must be between {min} and {max}, not {value}"
        )))
    }
}

/// A whole number from a value that was typed as a number.
pub(crate) fn whole(name: &str, value: f64) -> Result<usize> {
    if value >= 0.0 && value.fract() == 0.0 && value <= 1.0e9 {
        Ok(value as usize)
    } else {
        Err(CaseError::Invalid(format!(
            "{name} must be a whole number, not {value}"
        )))
    }
}

pub(crate) fn unknown(name: &str, of: &str) -> CaseError {
    CaseError::Invalid(format!("'{name}' is not a setting of {of}"))
}

#[cfg(test)]
mod tests;
mod unsteady;
