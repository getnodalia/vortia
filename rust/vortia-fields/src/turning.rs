// SPDX-License-Identifier: MIT OR Apache-2.0
//! The zones of a mesh that turn with a rotor, from the case's `constant/MRFProperties`.
//!
//! Each names a `cellZone` of the mesh (or `all`), an `origin`, an `axis`, `omega` in rad/s and the
//! `nonRotatingPatches`, those inside the zone that stand still. A patch that is not a wall is
//! never taken to turn; OpenFOAM closes to the flow those that are not in that list.
//!
//! A wall can also turn by itself, with no zone about it: its velocity is then
//! `rotatingWallVelocity`, with the same `origin`, `axis` and `omega` ([`Turn`]).
//!
//! And a zone can be one whose cells really move ([`TurningZone::read_moving`]), as OpenFOAM's
//! `constant/dynamicMeshDict` says with `solidBody` and `rotatingMotion`. The walls that move with
//! it are those whose velocity is `movingWallVelocity`.

use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, Entry, FoamFile, RawPolyMesh, Value};
use vortia_mesh::{Patch, PatchKind, PolyMesh};

use crate::VectorField;
use crate::error::{FieldError, Result};
use crate::field::{PatchField, pattern_matches};
use crate::value::FieldValue;

const FILE: &str = "constant/MRFProperties";
const MOVING_FILE: &str = "constant/dynamicMeshDict";

/// The condition of a wall that turns by itself.
pub const TURNING_WALL: &str = "rotatingWallVelocity";

/// The condition of a wall that moves with the mesh.
pub const MOVING_WALL: &str = "movingWallVelocity";

/// A steady turn about an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub origin: Vec3,
    /// Along the axis, in rad/s.
    pub omega: Vec3,
}

impl Turn {
    /// From `origin`, `axis` and `omega`; what is wrong with them otherwise.
    fn read(d: &Dictionary) -> std::result::Result<Self, &'static str> {
        let vector = |key: &str| d.value(key).and_then(Vec3::from_value);
        let finite = |v: &Vec3| v.norm().is_finite();
        let origin = vector("origin")
            .filter(finite)
            .ok_or("origin must be a vector")?;
        let axis = vector("axis")
            .filter(|a| a.norm() > 0.0 && finite(a))
            .ok_or("axis must be a vector that is not zero")?;
        // `omega 10;` or `omega constant 10;`, with its dimensions or without.
        let known = |v: &Value| (v.as_word()).is_none_or(|w| matches!(w, "constant" | "omega"));
        let omega = d
            .values("omega")
            .filter(|v| v.iter().all(known))
            .and_then(|v| v.last())
            .and_then(Value::as_scalar)
            .filter(|w| w.is_finite())
            .ok_or("omega must be one number, in rad/s")?;
        Ok(Self {
            origin,
            omega: axis / axis.norm() * omega,
        })
    }

    /// The turn of a wall whose velocity is [`TURNING_WALL`]; `None` for any other condition.
    pub fn of_wall<T>(patch: &PatchField<T>) -> Result<Option<Self>> {
        if patch.kind != TURNING_WALL {
            return Ok(None);
        }
        Self::read(&patch.settings).map(Some).map_err(|what| {
            FieldError::Invalid(format!("patch '{}': {TURNING_WALL}: {what}", patch.key))
        })
    }

    /// The velocity of what turns at `at`.
    pub fn velocity(&self, at: Vec3) -> Vec3 {
        self.omega.cross(at - self.origin)
    }

    /// The velocity of a wall face at `at` that faces `area`, without what the flat faces of a
    /// round wall would push through themselves.
    pub fn along(&self, at: Vec3, area: Vec3) -> Vec3 {
        let v = self.velocity(at);
        let size = area.dot(area);
        if size > 0.0 {
            v - area * (v.dot(area) / size)
        } else {
            v
        }
    }
}

/// A set of cells that turn about an axis.
#[derive(Debug, Clone, PartialEq)]
pub struct TurningZone {
    pub name: String,
    pub cells: Vec<usize>,
    pub turn: Turn,
    /// The patches that stand still, by name or pattern.
    still: Vec<String>,
    /// Those that move, when the cells do: the velocity of each wall says it.
    moving: Option<Vec<String>>,
}

fn invalid(what: impl std::fmt::Display) -> FieldError {
    FieldError::Invalid(format!("{FILE}: {what}"))
}

/// Whether an entry is switched off.
fn is_off(d: &Dictionary) -> bool {
    match d.value("active") {
        Some(Value::Word(w)) => matches!(w.as_str(), "no" | "off" | "false" | "n" | "f" | "none"),
        Some(Value::Label(v)) => *v == 0,
        _ => false,
    }
}

/// The cells of a zone of the mesh, or of all of it.
fn cells_of(
    zone: &str,
    case: &Path,
    mesh: &PolyMesh,
    bad: impl Fn(&str) -> FieldError,
) -> Result<Vec<usize>> {
    if zone == "all" {
        return Ok((0..mesh.n_cells()).collect());
    }
    let zones = RawPolyMesh::read_cell_zones_in(case.join("constant").join("polyMesh"))?;
    let found = zones.into_iter().find(|z| z.name == zone);
    let mut cells = found
        .ok_or_else(|| bad(&format!("the mesh has no cell zone '{zone}'")))?
        .cells;
    cells.sort_unstable();
    cells.dedup();
    if cells.last().is_none_or(|&c| c >= mesh.n_cells()) {
        return Err(bad(&format!(
            "the cell zone '{zone}' does not fit the mesh"
        )));
    }
    Ok(cells)
}

/// The block that says how a solid body moves, wherever each version of the file has it.
fn motion(d: &Dictionary) -> Option<&Dictionary> {
    if d.word("solidBodyMotionFunction").is_some() {
        return Some(d);
    }
    d.entries().find_map(|(_, entry)| match entry {
        Entry::Dict(inner) => motion(inner),
        _ => None,
    })
}

/// What `dynamicMeshDict` says of a mesh that moves; none if there is no such file or it leaves
/// the mesh still.
fn moving_file(case: &Path) -> Result<Option<Dictionary>> {
    let path = case.join(MOVING_FILE);
    if !(path.is_file() || path.with_extension("gz").is_file()) {
        return Ok(None);
    }
    let (_, d) = FoamFile::open(&path)?.dictionary()?;
    let still = match d.word("dynamicFvMesh") {
        Some(kind) => kind == "staticFvMesh",
        None => d.dict("mover").is_none(),
    };
    Ok(Some(d).filter(|_| !still))
}

/// Whether the case asks for a mesh that moves in time.
pub fn mesh_moves(case: &Path) -> Result<bool> {
    Ok(moving_file(case)?.is_some())
}

impl TurningZone {
    /// The zone whose cells turn in time; none if the case has no `dynamicMeshDict` or it leaves
    /// the mesh still.
    pub fn read_moving(case: &Path, mesh: &PolyMesh) -> Result<Option<Self>> {
        let bad = |what: &str| FieldError::Invalid(format!("{MOVING_FILE}: {what}"));
        let Some(d) = moving_file(case)? else {
            return Ok(None);
        };
        let Some(motion) = motion(&d) else {
            return Err(bad("only a solid body that turns can move"));
        };
        if motion.word("solidBodyMotionFunction") != Some("rotatingMotion") {
            return Err(bad("the only solidBodyMotionFunction is rotatingMotion"));
        }
        let turn =
            Turn::read(motion.dict("rotatingMotionCoeffs").unwrap_or(motion)).map_err(bad)?;
        let zone = motion.word("cellZone").or_else(|| d.word("cellZone"));
        let zone = zone.ok_or_else(|| bad("it needs 'cellZone'"))?;
        Ok(Some(Self {
            name: zone.to_owned(),
            cells: cells_of(zone, case, mesh, bad)?,
            turn,
            still: Vec::new(),
            moving: Some(Vec::new()),
        }))
    }

    /// Leaves turning only the walls whose velocity in `u` says that they move with the mesh.
    pub fn with_walls_of(mut self, u: &VectorField, mesh: &PolyMesh) -> Self {
        let moves = |p: &&Patch| u.patch_field(p).is_some_and(|f| f.kind == MOVING_WALL);
        self.moving = Some(
            (mesh.patches().iter().filter(moves))
                .map(|p| p.name.clone())
                .collect(),
        );
        self
    }

    /// The velocity of what turns with the zone at `at`.
    pub fn velocity(&self, at: Vec3) -> Vec3 {
        self.turn.velocity(at)
    }

    /// Whether the faces of `patch` that belong to its cells turn with it.
    pub fn turns(&self, patch: &Patch) -> bool {
        patch.kind == PatchKind::Wall
            && match &self.moving {
                Some(walls) => walls.contains(&patch.name),
                None => !self.still.iter().any(|n| pattern_matches(n, &patch.name)),
            }
    }

    /// The zones of `case` that are switched on; none if it has no such file.
    pub fn read_all(case: &Path, mesh: &PolyMesh) -> Result<Vec<Self>> {
        let path = case.join(FILE);
        if !(path.is_file() || path.with_extension("gz").is_file()) {
            return Ok(Vec::new());
        }
        let mut zones: Vec<Self> = Vec::new();
        let mut taken = vec![false; mesh.n_cells()];
        for (name, entry) in FoamFile::open(&path)?.dictionary()?.1.entries() {
            match entry {
                Entry::Dict(d) if !is_off(d) => {
                    let zone = Self::read(name, d, case, mesh)?;
                    for &c in &zone.cells {
                        if taken.get_mut(c).is_none_or(|t| std::mem::replace(t, true)) {
                            return Err(invalid(format!(
                                "{name}: another zone has some of its cells"
                            )));
                        }
                    }
                    zones.push(zone);
                }
                Entry::Directive(_) => {
                    return Err(invalid(format!("'{name}' is not supported here")));
                }
                _ => {}
            }
        }
        Ok(zones)
    }

    fn read(name: &str, d: &Dictionary, case: &Path, mesh: &PolyMesh) -> Result<Self> {
        let bad = |what: &str| invalid(format!("{name}: {what}"));
        let turn = Turn::read(d).map_err(bad)?;
        let zone = (d.word("cellZone")).ok_or_else(|| bad("it needs 'cellZone'"))?;
        let cells = cells_of(zone, case, mesh, bad)?;
        let still: Vec<String> = d
            .values("nonRotatingPatches")
            .and_then(|v| v.last())
            .and_then(Value::as_list)
            .map(|l| (l.iter().filter_map(Value::as_word).map(str::to_owned)).collect())
            .unwrap_or_default();
        for s in &still {
            if !mesh.patches().iter().any(|p| pattern_matches(s, &p.name)) {
                return Err(bad(&format!("no patch '{s}'")));
            }
        }
        Ok(Self {
            name: name.to_owned(),
            cells,
            turn,
            still,
            moving: None,
        })
    }
}
