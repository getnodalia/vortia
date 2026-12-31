// SPDX-License-Identifier: MIT OR Apache-2.0
//! The zones of a mesh that turn with a rotor, from the case's `constant/MRFProperties`.
//!
//! Each names a `cellZone` of the mesh (or `all`), an `origin`, an `axis`, `omega` in rad/s and the
//! `nonRotatingPatches`, those inside the zone that stand still. A patch that is not a wall is
//! never taken to turn; OpenFOAM closes to the flow those that are not in that list.

use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, Entry, FoamFile, RawPolyMesh, Value};
use vortia_mesh::{Patch, PatchKind, PolyMesh};

use crate::error::{FieldError, Result};
use crate::field::pattern_matches;
use crate::value::FieldValue;

const FILE: &str = "constant/MRFProperties";

/// A set of cells that turn about an axis.
#[derive(Debug, Clone, PartialEq)]
pub struct TurningZone {
    pub name: String,
    pub cells: Vec<usize>,
    pub origin: Vec3,
    /// Along the axis, in rad/s.
    pub omega: Vec3,
    /// The patches that stand still, by name or pattern.
    still: Vec<String>,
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

impl TurningZone {
    /// The velocity of what turns with the zone at `at`.
    pub fn velocity(&self, at: Vec3) -> Vec3 {
        self.omega.cross(at - self.origin)
    }

    /// Whether the faces of `patch` that belong to its cells turn with it.
    pub fn turns(&self, patch: &Patch) -> bool {
        patch.kind == PatchKind::Wall && !self.still.iter().any(|n| pattern_matches(n, &patch.name))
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
        let vector = |key: &str| d.value(key).and_then(Vec3::from_value);
        let finite = |v: &Vec3| v.norm().is_finite();
        let origin = vector("origin")
            .filter(finite)
            .ok_or_else(|| bad("origin must be a vector"))?;
        let axis = vector("axis")
            .filter(|a| a.norm() > 0.0 && finite(a))
            .ok_or_else(|| bad("axis must be a vector that is not zero"))?;
        // `omega 10;` or `omega constant 10;`, with its dimensions or without.
        let known = |v: &Value| (v.as_word()).is_none_or(|w| matches!(w, "constant" | "omega"));
        let omega = d
            .values("omega")
            .filter(|v| v.iter().all(known))
            .and_then(|v| v.last())
            .and_then(Value::as_scalar)
            .filter(|w| w.is_finite())
            .ok_or_else(|| bad("omega must be one number, in rad/s"))?;
        let zone = (d.word("cellZone")).ok_or_else(|| bad("it needs 'cellZone'"))?;
        let mut cells = if zone == "all" {
            (0..mesh.n_cells()).collect()
        } else {
            let zones = RawPolyMesh::read_cell_zones_in(case.join("constant").join("polyMesh"))?;
            let found = zones.into_iter().find(|z| z.name == zone);
            found
                .ok_or_else(|| bad(&format!("the mesh has no cell zone '{zone}'")))?
                .cells
        };
        cells.sort_unstable();
        cells.dedup();
        if cells.last().is_none_or(|&c| c >= mesh.n_cells()) {
            return Err(bad(&format!(
                "the cell zone '{zone}' does not fit the mesh"
            )));
        }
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
            origin,
            omega: axis / axis.norm() * omega,
            still,
        })
    }
}
