//! The polyhedral finite-volume mesh of Vortia's own CFD engine.
//!
//! - [`PolyMesh`]: topology in OpenFOAM's face-addressed layout, read from a
//!   case's `constant/polyMesh` or built in memory, and validated so nothing
//!   downstream can index out of range.
//! - [`MeshGeometry`]: face centres and area vectors, cell centres and volumes.
//! - [`check`]: the quality report `checkMesh` gives, from that geometry.
//! - [`blocks`]: structured hexahedral boxes, the start of the engine's mesher.
//! - [`tri2d`]: the unstructured 2D mesher, triangles made into prisms.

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

pub mod addressing;
pub mod blockmesh;
pub mod blocks;
pub mod bodymesh;
pub mod cavity;
pub mod cff;
pub mod cgns;
pub mod check;
pub mod elbow;
pub mod error;
pub mod fluent;
pub mod fluent_setup;
pub mod fluent_write;
pub mod geometry;
pub mod gltf;
pub mod gmsh;
mod lid;
pub mod obj;
pub mod periodic;
pub mod ply;
pub mod polymesh;
pub mod repair;
pub mod stl;
pub mod su2;
pub mod tri2d;
pub mod vectors;
pub mod wall;
pub mod wedge;
pub mod workbench;

pub use addressing::{Addressing, CellBlock};
pub use check::{MeshReport, check};
pub use error::{MeshError, Result};
pub use geometry::MeshGeometry;
pub use periodic::Across;
pub use polymesh::{Patch, PatchKind, PolyMesh};
