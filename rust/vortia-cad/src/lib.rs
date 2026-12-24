// SPDX-License-Identifier: GPL-3.0-or-later
//! CAD files as the closed triangle surfaces the body mesher takes.
//!
//! - [`dxf`]: DXF drawings (Forja's reader) as closed 2D outlines for the triangle mesher.
//! - [`step`]: STEP (ISO 10303) solids, read and tessellated by Nodalia's solidcore kernel.
//! - [`load`]: any surface file by its extension (STEP here, STL, OBJ, PLY and glTF in `vortia-mesh`).
//!
//! Lengths come out in metres, as the rest of Vortia has them.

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

pub mod dxf;
pub mod part;
pub mod step;

use std::path::Path;

use vortia_mesh::Result;
use vortia_mesh::stl::Stl;

/// Reads a surface file: STEP (`.step`, `.stp`) through the CAD kernel, STL, OBJ, PLY and glTF as they are.
pub fn load(path: &Path) -> Result<Stl> {
    load_with_notes(path).map(|(surface, _)| surface)
}

/// Reads a surface file as [`load`] does, with what its reader left out: the solids of a STEP
/// file that could not be used, and faces that could not be meshed. The surface lacks them.
pub fn load_with_notes(path: &Path) -> Result<(Stl, Vec<String>)> {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("step" | "stp") => step::read(path).map(|s| (s.surface, s.notes)),
        _ => Ok((Stl::load(path)?, Vec::new())),
    }
}
