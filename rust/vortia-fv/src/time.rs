//! Time derivatives of implicit schemes: how `∂ψ/∂t` at the end of a step is
//! read from the value there and the values one and two steps back.
//!
//! `Euler` is first-order; `backward` is the second-order three-level
//! formula for steps that need not be equal (OpenFOAM's `backward`,
//! Fluent's "Second Order Implicit"; the coefficients are the derivative at
//! the last point of the parabola through the three values).

use std::ops::{Mul, Sub};

use crate::error::{FvError, Result};
use crate::fvgeom::FvGeometry;
use crate::ldu::LduMatrix;
use crate::par;

/// `∂ψ/∂t ≈ new ψ − old ψ° + older ψ°°`, each in 1/s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeCoeffs {
    pub new: f64,
    pub old: f64,
    pub older: f64,
}

fn check(dt: f64) -> Result<()> {
    if dt > 0.0 && dt.is_finite() {
        Ok(())
    } else {
        Err(FvError::Setup(format!("time step {dt} is not positive")))
    }
}

impl TimeCoeffs {
    /// Implicit Euler with step `dt`.
    pub fn euler(dt: f64) -> Result<Self> {
        check(dt)?;
        let r = 1.0 / dt;
        Ok(Self {
            new: r,
            old: r,
            older: 0.0,
        })
    }

    /// The second-order backward formula with step `dt` after one of `before`.
    pub fn backward(dt: f64, before: f64) -> Result<Self> {
        check(dt)?;
        check(before)?;
        let r = 1.0 / dt;
        let new = 1.0 + dt / (dt + before);
        let older = dt * dt / (before * (dt + before));
        Ok(Self {
            new: r * new,
            old: r * (new + older),
            older: r * older,
        })
    }

    /// `old ψ° − older ψ°°`: the known part of the derivative, for one value.
    pub fn known<T>(&self, old: T, older: Option<T>) -> T
    where
        T: Copy + Mul<f64, Output = T> + Sub<Output = T>,
    {
        match older {
            Some(oo) if self.older != 0.0 => old * self.old - oo * self.older,
            _ => old * self.old,
        }
    }
}

/// Adds `∂ψ/∂t` to a scalar equation, `known` being what
/// [`TimeCoeffs::known`] gives in each cell.
pub fn ddt(m: &mut LduMatrix, fv: &FvGeometry, new: f64, known: &[f64]) {
    par::each2(&mut m.diag, &mut m.source, |c, d, s| {
        if let (Some(&v), Some(&k)) = (fv.volumes().get(c), known.get(c)) {
            *d += new * v;
            *s += k * v;
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::TimeCoeffs;

    /// The formula is exact for a parabola whatever the two steps are.
    #[test]
    fn backward_differentiates_a_parabola_exactly() {
        let f = |t: f64| 3.0 - 2.0 * t + 5.0 * t * t;
        for (dt, before) in [(0.1, 0.1), (0.12, 0.1), (0.03, 0.1)] {
            let t = 0.7;
            let c = TimeCoeffs::backward(dt, before).unwrap();
            let got = c.new * f(t) - c.known(f(t - dt), Some(f(t - dt - before)));
            assert!(
                (got - (-2.0 + 10.0 * t)).abs() < 1e-11,
                "{dt} {before}: {got}"
            );
        }
    }

    #[test]
    fn equal_steps_give_the_textbook_weights() {
        let c = TimeCoeffs::backward(0.5, 0.5).unwrap();
        assert_eq!((c.new, c.old, c.older), (3.0, 4.0, 1.0));
    }

    #[test]
    fn a_step_that_is_not_positive_is_refused() {
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(TimeCoeffs::euler(bad).is_err());
            assert!(TimeCoeffs::backward(1.0, bad).is_err());
        }
    }
}
