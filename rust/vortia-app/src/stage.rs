// SPDX-License-Identifier: GPL-3.0-or-later
//! The steps a study of a module goes through: what its window is open on.

/// A step of a study of heat, stress, solids or structures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// The shape that is studied.
    #[default]
    Geometry,
    Material,
    /// What holds, loads, heats or cools it.
    Conditions,
    /// How it is solved.
    Analysis,
    Results,
}
