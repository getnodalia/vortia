//! Solvers of Vortia's CFD engine, run on a case directory.
//!
//! A solver reads the same case OpenFOAM's counterpart reads and writes the
//! same files, so each can be checked against OpenFOAM on one case.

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

pub mod buoyant;
pub mod cancel;
pub mod case;
pub(crate) mod coded;
pub mod conjugate;
pub mod control;
pub(crate) mod convergence;
pub(crate) mod driven;
pub mod error;
pub(crate) mod explicit;
mod far_field;
mod frames;
pub(crate) mod gas_turbulence;
pub(crate) mod heat;
pub mod ico;
pub(crate) mod kepsilon;
pub(crate) mod komegasst;
pub mod laplacian;
mod lusgs;
pub(crate) mod marching;
mod mean_flow;
pub(crate) mod monitors;
mod openings;
mod periodic_heat;
pub mod pimple;
pub mod potential;
pub(crate) mod rans;
pub(crate) mod realizable;
pub mod rho_central;
pub mod rho_simple;
mod runaway;
pub mod scalar_transport;
pub mod set_fields;
pub mod simple;
mod sliding;
pub mod solid;
pub(crate) mod spalart;
pub(crate) mod thermo;
mod vortex;
mod wall_heat;

pub use case::Case;
pub use error::{Result, SolverError};
use vortia_fv::par;

/// Runs the solver the case's `controlDict` names in `application`, or, in
/// OpenFOAM 13's form, in the `solver` module that `foamRun` runs.
///
/// It runs on as many threads as [`vortia_fv::thread_count`] allows and gives the same numbers on
/// any of them. `log` is called on the caller's thread, which waits for the run meanwhile.
pub fn run(case: &Case, log: impl FnMut(&str)) -> Result<()> {
    let flags = cancel::Flags::of_this_thread();
    par::with_threads_telling(vortia_fv::thread_count(), log, |say| {
        flags.hold(|| {
            run_here(case, |line| {
                if !say(line) {
                    cancel::stop();
                }
            })
        })
    })
}

fn run_here(case: &Case, log: impl FnMut(&str)) -> Result<()> {
    match case.application() {
        Some("laplacianFoam") => laplacian::run(case, log).map(|_| ()),
        Some("scalarTransportFoam") => scalar_transport::run(case, log).map(|_| ()),
        Some("buoyantBoussinesqSimpleFoam") => buoyant::run(case, log).map(|_| ()),
        Some("icoFoam") => ico::run(case, log).map(|_| ()),
        Some("simpleFoam") => simple::run(case, log).map(|_| ()),
        Some("potentialFoam") => potential::run(case, log).map(|_| ()),
        Some("pimpleFoam") => pimple::run(case, log).map(|_| ()),
        Some("rhoCentralFoam") => rho_central::run(case, log).map(|_| ()),
        Some("vortiaCentralFoam") => rho_central::run_vortia(case, log).map(|_| ()),
        Some("rhoSimpleFoam") => rho_simple::run(case, log).map(|_| ()),
        Some("foamRun") | None => run_module(case, log),
        Some(other) => Err(SolverError::Setup(format!(
            "the engine has no counterpart of '{other}' yet"
        ))),
    }
}

/// OpenFOAM 13's `solver <module>;` of the `controlDict`.
fn run_module(case: &Case, log: impl FnMut(&str)) -> Result<()> {
    match case.control_word("solver") {
        // Steady or transient follows `ddt(U)`, as the module decides it.
        Some("incompressibleFluid") => match laplacian::Ddt::read(case, "ddt(U)")? {
            laplacian::Ddt::Steady => simple::run(case, log).map(|_| ()),
            laplacian::Ddt::Euler | laplacian::Ddt::Backward => pimple::run(case, log).map(|_| ()),
        },
        Some(module) => Err(SolverError::Setup(format!(
            "controlDict names the solver module '{module}' (OpenFOAM 13's foamRun); the engine has no counterpart of it yet, set an 'application' it knows"
        ))),
        None => Err(SolverError::Setup(
            "controlDict names no 'application'".into(),
        )),
    }
}
