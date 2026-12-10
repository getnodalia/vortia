// SPDX-License-Identifier: GPL-3.0-or-later
//! Vortia's finite-element analysis on triangles.
//!
//! A region of the plane bounded by named lines (the same [`vortia_mesh::tri2d::Region`] the
//! CFD mesher takes) is cut into linear triangles and solved: [`heat`] conducts heat through
//! it, steady or in time, with fixed temperatures, heat flux, convection and heat sources, and
//! [`elasticity`] deforms it, in plane stress or plane strain, under supports, tractions,
//! pressures and gravity.
//! Units are SI (metres, watts, kelvin or degrees Celsius for temperatures, which only ever
//! appear as differences).
//!
//! Everything a model says is untrusted: it is validated before any matrix is built, sizes
//! are capped, and failures (a body nothing holds, a number out of range, a solver that does not
//! converge) come back as an [`Error`] that says what.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod abaqus_solid;
pub mod elasticity;
pub mod heat;
pub mod mesh_solid;
pub mod prism;
pub mod shapes;
pub mod solid;
pub mod sparse;
mod tet10;

pub use elasticity::{
    Condition as ElasticCondition, ElasticModel, ElasticSolution, Kind as ElasticKind,
    LineReaction, Material as ElasticMaterial, solve_elastic,
};
pub use heat::{
    BoundaryHeat, Condition, HeatBalance, HeatModel, HeatSolution, Material, Transient, solve_heat,
};
pub use mesh_solid::{Kind as MeshKind, MeshElement, MeshModel, MeshSolution, solve_mesh};
pub use prism::{PrismModel, solve_prism, solve_prism_with};
pub use solid::{
    Face, Load as SolidLoad, Order, SolidModel, SolidSolution, Support, solve_solid,
    solve_solid_with,
};

/// The most triangles a model may have.
pub const MAX_TRIANGLES: usize = 250_000;

/// What can go wrong when building or solving a model.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    /// A model that is not valid (a bad number, a condition on a line that does not exist).
    #[error("{0}")]
    Invalid(String),
    /// The mesher could not cut the region.
    #[error("{0}")]
    Mesh(String),
    /// A system nothing holds, or a number that is not finite.
    #[error("{0}")]
    Singular(String),
    /// The iterative solver did not reach its tolerance.
    #[error("{0}")]
    NotConverged(String),
}

impl From<vortia_mesh::MeshError> for Error {
    fn from(e: vortia_mesh::MeshError) -> Self {
        Error::Mesh(e.to_string())
    }
}
