//! A reproducible CFD study: one drawing, one set of numbers, and the same geometry solved as
//! potential flow and as viscous RANS, then again on a finer mesh, with the checks that say how
//! far each result can be trusted, the exports that go to ParaView, a spreadsheet or a report,
//! and the record of what made each result.
//!
//! A study is a folder:
//!
//! ```text
//! geometry/NAME.dxf       the drawing (layers name the boundaries: inlet, outlet, symmetry, wall)
//! study-settings.json     speed, viscosity, cell size, sections… (edit it, then run again)
//! cases/potential         potential flow, on the base mesh
//! cases/rans              k-ω SST RANS, on the base mesh
//! cases/rans-fine         k-ω SST RANS, on a mesh with smaller cells
//! results/                CSV, VTU, SVG and a summary
//! study.json              the sealed record: inputs, hashes, checks, state
//! archive/NNN/            what an earlier run made, kept when its inputs changed
//! .vortia-run-*/          retained diagnostics from an incomplete attempt
//! ```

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

mod hash;
mod import;
mod measure;
mod plot;
mod run;
mod settings;
mod status;
mod storage;

use std::fmt;
use std::path::{Path, PathBuf};

pub use import::{Boundary, Import, Role, inspect};
pub use run::{RunSummary, run};
pub use settings::Settings;
pub use status::{State, Status, status};

/// What went wrong, in words that say what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudyError(pub String);

impl fmt::Display for StudyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StudyError {}

pub type Result<T> = std::result::Result<T, StudyError>;

/// The schema name of `study.json`.
pub const SCHEMA: &str = "vortia.study";

pub(crate) const SETTINGS_FILE: &str = "study-settings.json";
pub(crate) const MANIFEST_FILE: &str = "study.json";

pub(crate) fn io_err(what: &str, path: &Path, e: std::io::Error) -> StudyError {
    StudyError(format!("cannot {what} {}: {e}", path.display()))
}

/// The one `.dxf` of a study's `geometry` folder.
pub(crate) fn drawing_path(dir: &Path) -> Result<PathBuf> {
    let folder = dir.join("geometry");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map_err(|e| io_err("read", &folder, e))?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dxf")))
        .collect();
    found.sort();
    match found.len() {
        1 => found.pop().ok_or_else(|| StudyError("no drawing".into())),
        0 => Err(StudyError(format!(
            "{} holds no .dxf drawing",
            folder.display()
        ))),
        n => Err(StudyError(format!(
            "{} holds {n} drawings; a study uses exactly one",
            folder.display()
        ))),
    }
}

/// Starts a study in `dir` (which must not exist or be empty) from the drawing `dxf`: copies it,
/// reads it as a region, writes the settings, and returns what was understood. A drawing that
/// cannot be a flow region is refused with what to change, and nothing is written.
pub fn new(dir: &Path, dxf: &Path, overrides: &[(String, f64)]) -> Result<Import> {
    let bytes = std::fs::read(dxf).map_err(|e| io_err("read", dxf, e))?;
    let mut settings = Settings::default();
    let mut sized = false;
    for (name, value) in overrides {
        sized |= name.replace('-', "_") == "cell_size";
        settings.set(name, *value)?;
    }
    let found = inspect(&bytes, settings.scale)?;
    if !sized {
        // About a hundred cells along the longest side, coarser at the edges the flow does not hug.
        let longest = found.extent_mm.0.max(found.extent_mm.1);
        settings.cell_size = (longest / 100.0).max(1.0e-3);
        if !overrides
            .iter()
            .any(|(n, _)| n.replace('-', "_") == "far_cell_size")
        {
            settings.far_cell_size = 2.0 * settings.cell_size;
        }
    }
    settings.check()?;
    if !found.problems.is_empty() {
        return Err(StudyError(format!(
            "the drawing is not ready to be a study:\n{}",
            found.text(settings.scale)
        )));
    }
    if dir.exists() && std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some()) {
        return Err(StudyError(format!(
            "{} already exists and is not empty",
            dir.display()
        )));
    }
    let geometry = dir.join("geometry");
    std::fs::create_dir_all(&geometry).map_err(|e| io_err("create", &geometry, e))?;
    let name = dxf
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "drawing.dxf".into());
    let target = geometry.join(&name);
    std::fs::write(&target, &bytes).map_err(|e| io_err("write", &target, e))?;
    let file = dir.join(SETTINGS_FILE);
    let text = serde_json::to_string_pretty(&settings.to_json()).unwrap_or_default();
    std::fs::write(&file, text + "\n").map_err(|e| io_err("write", &file, e))?;
    Ok(found)
}
