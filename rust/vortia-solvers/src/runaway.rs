//! Ends a run that has blown up.
//!
//! The implicit solvers can go on with numbers that grow without limit: every linear system still
//! solves, no value is infinite yet, and the run reaches its last step as if nothing were wrong.
//! No flow these solvers are for comes anywhere near the speed of light, so past it the numbers
//! are not a solution of anything, whatever the case.

use crate::error::{Result, SolverError};
use vortia_core::Vec3;

/// The speed no flow has, in m/s.
const LIGHT: f64 = 299_792_458.0;

/// An error when a speed of `u` is past any flow's, or is not a number.
pub(crate) fn check(time: &str, u: &[Vec3]) -> Result<()> {
    let fastest =
        u.iter().map(|v| v.norm()).fold(
            0.0,
            |a: f64, b| {
                if b.is_nan() { f64::INFINITY } else { a.max(b) }
            },
        );
    if fastest <= LIGHT {
        return Ok(());
    }
    Err(SolverError::Setup(format!(
        "the run blew up before {time}: speeds grew without limit; try lower relaxation factors, a \
         shorter time step or a mesh whose cells change less in size from one to the next"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_past_any_speed_is_ended() {
        let v = |x: f64| Vec3 { x, y: 0.0, z: 0.0 };
        assert!(check("10", &[v(3.0e3), v(-50.0)]).is_ok());
        assert!(check("10", &[]).is_ok());
        for bad in [1.0e9, -1.0e40, f64::INFINITY, f64::NAN] {
            let error = check("250", &[v(1.0), v(bad), v(2.0)]).unwrap_err();
            assert!(error.to_string().contains("blew up before 250"), "{error}");
        }
    }
}
