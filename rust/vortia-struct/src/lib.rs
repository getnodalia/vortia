// SPDX-License-Identifier: GPL-3.0-or-later
//! Vortia's structural analysis: plane beams, frames and trusses.
//!
//! A [`Model`] holds nodes, members, supports and loads in SI units (metres, newtons, pascals).
//! [`solve`] runs the direct stiffness method with Euler–Bernoulli members (axial, shear and
//! bending, end releases, springs and settling supports) and returns the displacements, the
//! reactions, each member's end forces and its axial, shear, bending-moment and deflection
//! diagrams, plus a global equilibrium check. [`text`] reads and writes a plain-text model
//! (kilonewtons, metres, gigapascals) and [`sections`] builds cross-section properties and
//! holds a catalogue of rolled steel sections.
//!
//! Sign conventions: members run from their start node to their end node, with local x along
//! the member and local y to its left. Axial force is positive in tension, shear positive when
//! the left face goes up, bending moment positive when it sags (tension on the local-y-negative
//! side) and deflection positive along local y. Loads are positive along the global axes and
//! counter-clockwise for moments.
//!
//! Everything a model or a text file says is untrusted: it is validated before any matrix is
//! built, sizes are capped, and failures (a mechanism, a bad reference, a number out of range)
//! come back as an [`Error`] that says what and where.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod buckling;
pub mod diagram;
pub mod dynamic;
pub mod edit;
pub mod element;
pub mod examples;
pub mod exchange;
pub mod generate;
pub mod modal;
pub mod model;
pub mod report;
pub mod sections;
pub mod solver;
pub mod space;
pub mod space_edit;
pub mod space_text;
pub mod spectral;
pub mod text;

pub use buckling::{Buckling, BucklingMember, BucklingMode, SecondOrder, buckling, second_order};
pub use dynamic::{Dynamic, Excitation, Pulse, respond};
pub use modal::{Modal, Mode, modal};
pub use model::{
    Kind, LoadKind, Material, Member, MemberLoad, Model, Node, NodeLoad, NodeMass, Section, Support,
};
pub use solver::{MemberResult, Reaction, Solution, solve};
pub use space::{
    SpaceBuckling, SpaceBucklingMember, SpaceBucklingMode, SpaceDirection, SpaceEnvelope,
    SpaceLoadKind, SpaceMember, SpaceMemberLoad, SpaceMemberResult, SpaceModal, SpaceMode,
    SpaceModeResponse, SpaceModel, SpaceNode, SpaceNodeLoad, SpaceReaction, SpaceSeismic,
    SpaceSolution, SpaceSupport, solve_space, space_buckling, space_modal, space_seismic,
};
pub use space_text::{is_space, parse_space, space_to_text};

/// What can go wrong when building, reading or solving a structure.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    /// A model that is not valid (a missing node, a zero-length member, a bad number).
    #[error("{0}")]
    Invalid(String),
    /// A structure that is not held in place or has a mechanism.
    #[error("{0}")]
    Mechanism(String),
    /// A line of a text model that cannot be read.
    #[error("line {line}: {what}")]
    Parse {
        /// The line number, counted from 1.
        line: usize,
        /// What is wrong with it.
        what: String,
    },
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn invalid<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(what.into()))
}
