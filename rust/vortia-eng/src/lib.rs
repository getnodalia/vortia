// SPDX-License-Identifier: GPL-3.0-or-later
//! Vortia's engineering toolbox: the closed-form and small-iteration engines an aerospace,
//! thermal or fluid engineer reaches for before (and after) running a CFD case.
//!
//! Every function is pure, takes SI units and returns a [`Result`] instead of panicking, so a
//! bad input (a negative pressure, a Mach number below one where the relation needs a
//! supersonic flow, a Reynolds number outside a correlation's range) is reported with the
//! number that caused it. Each module names the textbook relation or published correlation it
//! implements and its range of validity, and its tests compare against published tables
//! (the NACA 1135 gas-dynamics tables, the 1976 Standard Atmosphere) or exact solutions.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`atmosphere`] | The 1976 International Standard Atmosphere, speeds and Reynolds number |
//! | [`gasdynamics`] | Isentropic flow, normal and oblique shocks, Prandtl–Meyer, Fanno, Rayleigh, nozzles |
//! | [`propulsion`] | Rocket equation, nozzle performance, orbits and transfers |
//! | [`aero`] | Thin-airfoil theory, Glauert lifting line, drag polar |
//! | [`thermal`] | Convection correlations, fins, resistances, transient conduction, radiation, heat exchangers |
//! | [`pipeflow`] | Friction, minor losses, pipe networks, open channels, orifices, water hammer |
//! | [`fluids`] | Air and water properties |
//! | [`calc`] | The catalogue of calculators the command line and the application share |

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

pub mod aero;
pub mod atmosphere;
pub mod calc;
pub mod fluids;
pub mod gasdynamics;
pub mod mechanics;
pub mod pipeflow;
pub mod propulsion;
pub mod solve;
pub mod thermal;
pub mod tube_bank;

/// What can go wrong in a calculation: an input outside what the relation is defined for, or
/// an iteration that did not settle.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    /// An input outside the range the relation is defined for (`what` says which and why).
    #[error("{what}")]
    Domain {
        /// The quantity and the range it must be in.
        what: String,
    },
    /// An iteration that did not reach its tolerance.
    #[error("{what} did not converge")]
    NoConvergence {
        /// What was being solved.
        what: String,
    },
    /// A request for a state that does not exist (no oblique shock at this deflection, say).
    #[error("{what}")]
    NoSolution {
        /// Why there is none.
        what: String,
    },
}

/// The toolbox's result type.
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn domain<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::Domain { what: what.into() })
}

pub(crate) fn no_solution<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::NoSolution { what: what.into() })
}

/// Fails unless `value` is finite and `> 0`.
pub(crate) fn positive(name: &str, value: f64) -> Result<f64> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        domain(format!("{name} must be a positive number, got {value}"))
    }
}

/// Fails unless `value` is finite and `>= 0`.
pub(crate) fn non_negative(name: &str, value: f64) -> Result<f64> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        domain(format!("{name} must not be negative, got {value}"))
    }
}

/// Fails unless `value` is finite.
pub(crate) fn finite(name: &str, value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        domain(format!("{name} must be a finite number, got {value}"))
    }
}

/// The ratio of specific heats must be `> 1` for the compressible relations.
pub(crate) fn gamma_ok(gamma: f64) -> Result<f64> {
    if gamma.is_finite() && gamma > 1.0 && gamma <= 3.0 {
        Ok(gamma)
    } else {
        domain(format!(
            "the ratio of specific heats must be between 1 and 3, got {gamma}"
        ))
    }
}
