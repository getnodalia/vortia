// SPDX-License-Identifier: GPL-3.0-or-later
//! Incompressible flow in pipes and channels: friction, minor losses, flow and diameter
//! sizing, parallel pipes, pump operating points, orifices, open channels and water hammer.
//!
//! * Friction is the Darcy–Weisbach factor: `64/Re` when laminar, Colebrook–White when
//!   turbulent, and Churchill's single expression across the transition ([`friction_factor`]).
//! * Open channels use Manning's equation on a trapezoidal section (a rectangle is `side_slope
//!   = 0`).
//! * Water hammer is Joukowsky's surge with the Korteweg wave speed.
//!
//! Units are SI throughout: metres, seconds, pascals, kg/m³.

use crate::fluids::{Fluid, G0};
use crate::solve::brent;
use crate::{Error, Result, domain, non_negative, positive};
use std::f64::consts::PI;

/// Laminar flow below this Reynolds number.
pub const RE_LAMINAR: f64 = 2300.0;
/// Fully turbulent above this Reynolds number.
pub const RE_TURBULENT: f64 = 4000.0;

/// Typical minor-loss coefficients `K` (loss = `K ρ V²/2`), from the usual handbook values.
pub mod loss {
    /// Sharp-edged pipe entrance.
    pub const ENTRANCE_SHARP: f64 = 0.5;
    /// Well-rounded entrance (`r/D > 0.15`).
    pub const ENTRANCE_ROUNDED: f64 = 0.04;
    /// Submerged exit into a reservoir: all the velocity head is lost.
    pub const EXIT: f64 = 1.0;
    /// Regular 90° flanged elbow.
    pub const ELBOW_90_FLANGED: f64 = 0.3;
    /// Regular 90° threaded elbow.
    pub const ELBOW_90_THREADED: f64 = 1.5;
    /// Fully open gate valve.
    pub const GATE_VALVE_OPEN: f64 = 0.15;
    /// Fully open globe valve.
    pub const GLOBE_VALVE_OPEN: f64 = 10.0;
    /// Swing check valve.
    pub const CHECK_VALVE_SWING: f64 = 2.0;
}

/// Loss coefficient of a sudden expansion, referred to the upstream velocity
/// (Borda–Carnot): `(1 − β²)²`, `β = d₁/d₂ < 1`.
pub fn sudden_expansion(beta: f64) -> Result<f64> {
    if !(0.0..=1.0).contains(&beta) {
        return domain(format!("the diameter ratio must lie in 0–1, got {beta}"));
    }
    Ok((1.0 - beta * beta).powi(2))
}

/// Loss coefficient of a sudden contraction, referred to the downstream velocity:
/// `0.5 (1 − β²)`, `β = d₂/d₁ < 1`.
pub fn sudden_contraction(beta: f64) -> Result<f64> {
    if !(0.0..=1.0).contains(&beta) {
        return domain(format!("the diameter ratio must lie in 0–1, got {beta}"));
    }
    Ok(0.5 * (1.0 - beta * beta))
}

/// Colebrook–White friction factor for turbulent flow (`Re >= 4000`), by Brent's method on
/// `1/√f + 2 log₁₀(ε/(3.7 D) + 2.51/(Re √f)) = 0`.
pub fn colebrook(re: f64, relative_roughness: f64) -> Result<f64> {
    positive("Reynolds number", re)?;
    non_negative("relative roughness", relative_roughness)?;
    if relative_roughness >= 0.05 {
        return domain(format!(
            "the relative roughness must be below 0.05, got {relative_roughness}"
        ));
    }
    let g = |x: f64| x + 2.0 * (relative_roughness / 3.7 + 2.51 * x / re).log10();
    // x = 1/√f; the root lies between the smoothest and the roughest plausible pipe.
    let x = brent(g, 2.0, 40.0, 1e-13)?;
    Ok(1.0 / (x * x))
}

/// Haaland's explicit approximation to Colebrook (within about 1.5 %).
pub fn haaland(re: f64, relative_roughness: f64) -> Result<f64> {
    positive("Reynolds number", re)?;
    non_negative("relative roughness", relative_roughness)?;
    let t = -1.8 * ((relative_roughness / 3.7).powf(1.11) + 6.9 / re).log10();
    Ok(1.0 / (t * t))
}

/// Churchill's friction factor, one smooth expression for every Reynolds number (it is
/// `64/Re` when laminar and tracks Colebrook when turbulent).
pub fn churchill(re: f64, relative_roughness: f64) -> Result<f64> {
    positive("Reynolds number", re)?;
    non_negative("relative roughness", relative_roughness)?;
    let a = (2.457 * (1.0 / ((7.0 / re).powf(0.9) + 0.27 * relative_roughness)).ln()).powi(16);
    let b = (37_530.0 / re).powi(16);
    Ok(8.0 * ((8.0 / re).powi(12) + 1.0 / (a + b).powf(1.5)).powf(1.0 / 12.0))
}

/// Darcy friction factor: `64/Re` below 2300, Colebrook above 4000, and Churchill in between
/// (where the flow is genuinely uncertain).
pub fn friction_factor(re: f64, relative_roughness: f64) -> Result<f64> {
    positive("Reynolds number", re)?;
    if re < RE_LAMINAR {
        Ok(64.0 / re)
    } else if re >= RE_TURBULENT {
        colebrook(re, relative_roughness)
    } else {
        churchill(re, relative_roughness)
    }
}

/// The flow regime of a pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Regime {
    /// `Re < 2300`.
    Laminar,
    /// `2300 <= Re < 4000`: the estimate is uncertain.
    Transitional,
    /// `Re >= 4000`.
    Turbulent,
}

/// A straight run of circular pipe with its fittings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pipe {
    /// Inside diameter, m.
    pub diameter: f64,
    /// Length, m.
    pub length: f64,
    /// Absolute roughness `ε`, m (commercial steel 4.5e-5, drawn tubing 1.5e-6, concrete 1e-3).
    pub roughness: f64,
    /// Sum of the minor-loss coefficients of the fittings, referred to this pipe's velocity.
    pub k_minor: f64,
}

/// What a flow through a [`Pipe`] costs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loss {
    /// Mean velocity, m/s.
    pub velocity: f64,
    /// Reynolds number.
    pub re: f64,
    /// Darcy friction factor.
    pub f: f64,
    /// Friction pressure drop, Pa.
    pub dp_friction: f64,
    /// Fitting pressure drop, Pa.
    pub dp_minor: f64,
    /// Total pressure drop, Pa.
    pub dp: f64,
    /// The same as a head of the fluid, m.
    pub head: f64,
    /// Laminar, transitional or turbulent.
    pub regime: Regime,
}

impl Pipe {
    fn check(&self) -> Result<()> {
        positive("diameter", self.diameter)?;
        positive("length", self.length)?;
        non_negative("roughness", self.roughness)?;
        non_negative("minor-loss coefficient", self.k_minor)?;
        Ok(())
    }

    /// Cross-section area, m².
    pub fn area(&self) -> f64 {
        PI * self.diameter * self.diameter / 4.0
    }

    /// The pressure drop of volume flow `q` (m³/s) of `fluid`.
    pub fn loss(&self, q: f64, fluid: &Fluid) -> Result<Loss> {
        self.check()?;
        if !q.is_finite() || q < 0.0 {
            return domain(format!("the flow rate must not be negative, got {q}"));
        }
        let velocity = q / self.area();
        if q == 0.0 {
            return Ok(Loss {
                velocity,
                re: 0.0,
                f: 0.0,
                dp_friction: 0.0,
                dp_minor: 0.0,
                dp: 0.0,
                head: 0.0,
                regime: Regime::Laminar,
            });
        }
        let re = fluid.reynolds(velocity, self.diameter);
        let f = friction_factor(re, self.roughness / self.diameter)?;
        let dynamic = 0.5 * fluid.density * velocity * velocity;
        let dp_friction = f * self.length / self.diameter * dynamic;
        let dp_minor = self.k_minor * dynamic;
        let dp = dp_friction + dp_minor;
        let regime = if re < RE_LAMINAR {
            Regime::Laminar
        } else if re < RE_TURBULENT {
            Regime::Transitional
        } else {
            Regime::Turbulent
        };
        Ok(Loss {
            velocity,
            re,
            f,
            dp_friction,
            dp_minor,
            dp,
            head: dp / (fluid.density * G0),
            regime,
        })
    }

    /// The volume flow (m³/s) that produces a pressure drop `dp` (Pa).
    pub fn flow_for_pressure_drop(&self, dp: f64, fluid: &Fluid) -> Result<f64> {
        self.check()?;
        non_negative("pressure drop", dp)?;
        if dp == 0.0 {
            return Ok(0.0);
        }
        // The drop grows monotonically with the flow; bracket it from a tiny flow up to one
        // that is certainly beyond (a 1000 m/s pipe).
        let hi = 1000.0 * self.area();
        let mut failed = false;
        let q = brent(
            |q| match self.loss(q, fluid) {
                Ok(l) => l.dp - dp,
                Err(_) => {
                    failed = true;
                    f64::NAN
                }
            },
            hi * 1e-12,
            hi,
            1e-12,
        )?;
        if failed {
            return Err(Error::NoConvergence {
                what: "the pipe flow".into(),
            });
        }
        Ok(q)
    }
}

/// The inside diameter (m) of a pipe of the given length and roughness that carries `q`
/// without exceeding the pressure drop `dp`.
pub fn diameter_for_pressure_drop(
    q: f64,
    dp: f64,
    length: f64,
    roughness: f64,
    k_minor: f64,
    fluid: &Fluid,
) -> Result<f64> {
    positive("flow rate", q)?;
    positive("pressure drop", dp)?;
    positive("length", length)?;
    // Colebrook holds up to e/D = 0.05, so the search starts at the narrowest pipe it covers.
    let lo = (roughness / 0.049).max(1e-4);
    let hi = 10.0;
    let drop_at = |d: f64| {
        Pipe {
            diameter: d,
            length,
            roughness,
            k_minor,
        }
        .loss(q, fluid)
        .map(|l| l.dp)
        .unwrap_or(f64::NAN)
    };
    let (at_lo, at_hi) = (drop_at(lo), drop_at(hi));
    if !(at_hi <= dp && at_lo > dp) {
        return crate::no_solution(format!(
            "no diameter between {lo} m and {hi} m carries {q} m³/s within {dp} Pa"
        ));
    }
    brent(|d| drop_at(d) - dp, lo, hi, 1e-12)
}

/// How a flow divides among pipes joining the same two nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    /// The common pressure drop across the branches, Pa.
    pub dp: f64,
    /// The flow in each branch, m³/s, in the order given.
    pub flows: Vec<f64>,
}

/// Splits `q_total` among parallel pipes: each carries the flow that gives the same drop.
pub fn parallel_split(pipes: &[Pipe], q_total: f64, fluid: &Fluid) -> Result<Split> {
    positive("total flow", q_total)?;
    if pipes.is_empty() {
        return domain("at least one pipe is needed");
    }
    let total_at = |dp: f64| -> f64 {
        pipes
            .iter()
            .map(|p| p.flow_for_pressure_drop(dp, fluid).unwrap_or(f64::NAN))
            .sum()
    };
    // Bracket the drop: grow it until the branches carry more than asked.
    let mut hi = 1.0;
    let mut tries = 0;
    while total_at(hi) < q_total {
        hi *= 4.0;
        tries += 1;
        if tries > 60 || !hi.is_finite() {
            return Err(Error::NoConvergence {
                what: "the parallel split".into(),
            });
        }
    }
    let dp = brent(|dp| total_at(dp) - q_total, 0.0, hi, 1e-12)?;
    let flows = pipes
        .iter()
        .map(|p| p.flow_for_pressure_drop(dp, fluid))
        .collect::<Result<Vec<_>>>()?;
    Ok(Split { dp, flows })
}

/// Where a pump meets the system it feeds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OperatingPoint {
    /// Flow, m³/s.
    pub q: f64,
    /// Head delivered by the pump and demanded by the system, m.
    pub head: f64,
}

/// The intersection of a pump curve `pump(q)` (head, falling with flow) and a system curve
/// `system(q)` (head, rising with flow), searched in `0..=q_max`.
pub fn operating_point(
    pump: impl Fn(f64) -> f64,
    system: impl Fn(f64) -> f64,
    q_max: f64,
) -> Result<OperatingPoint> {
    positive("maximum flow", q_max)?;
    let gap = |q: f64| pump(q) - system(q);
    if gap(0.0) <= 0.0 {
        return crate::no_solution(
            "the pump cannot lift the fluid at zero flow (shut-off head below the static head)",
        );
    }
    if gap(q_max) >= 0.0 {
        return crate::no_solution(format!(
            "the pump still out-delivers the system at {q_max} m³/s; raise the search limit"
        ));
    }
    let q = brent(gap, 0.0, q_max, 1e-13)?;
    Ok(OperatingPoint { q, head: pump(q) })
}

/// Flow through an orifice, nozzle or venturi (ISO 5167 form):
/// `Q = Cd A_t √(2 Δp/ρ) / √(1 − β⁴)`.
pub fn orifice_flow(cd: f64, d_throat: f64, d_pipe: f64, dp: f64, rho: f64) -> Result<f64> {
    positive("discharge coefficient", cd)?;
    positive("throat diameter", d_throat)?;
    positive("pipe diameter", d_pipe)?;
    non_negative("pressure difference", dp)?;
    positive("density", rho)?;
    let beta = d_throat / d_pipe;
    if beta >= 1.0 {
        return domain(format!(
            "the throat must be narrower than the pipe, β = {beta}"
        ));
    }
    let area = PI * d_throat * d_throat / 4.0;
    Ok(cd * area * (2.0 * dp / rho).sqrt() / (1.0 - beta.powi(4)).sqrt())
}

/// A prismatic channel section: bottom width and side slope (horizontal : vertical).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Section {
    /// Bottom width, m.
    pub width: f64,
    /// Side slope `z` (1 means 45°); `0` is a rectangle.
    pub side_slope: f64,
}

/// The geometry and flow of a section at one depth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelFlow {
    /// Flow area, m².
    pub area: f64,
    /// Wetted perimeter, m.
    pub perimeter: f64,
    /// Free-surface width, m.
    pub top_width: f64,
    /// Mean velocity, m/s.
    pub velocity: f64,
    /// Volume flow (Manning), m³/s.
    pub q: f64,
    /// Froude number `V/√(g A/T)`.
    pub froude: f64,
}

impl Section {
    fn check(&self) -> Result<()> {
        positive("bottom width", self.width)?;
        non_negative("side slope", self.side_slope)?;
        Ok(())
    }

    /// Flow at depth `y` on bed slope `slope` with Manning roughness `n`.
    pub fn flow(&self, y: f64, n: f64, slope: f64) -> Result<ChannelFlow> {
        self.check()?;
        positive("depth", y)?;
        positive("Manning n", n)?;
        positive("bed slope", slope)?;
        let area = (self.width + self.side_slope * y) * y;
        let perimeter = self.width + 2.0 * y * (1.0 + self.side_slope * self.side_slope).sqrt();
        let top_width = self.width + 2.0 * self.side_slope * y;
        let r = area / perimeter;
        let velocity = r.powf(2.0 / 3.0) * slope.sqrt() / n;
        let froude = velocity / (G0 * area / top_width).sqrt();
        Ok(ChannelFlow {
            area,
            perimeter,
            top_width,
            velocity,
            q: velocity * area,
            froude,
        })
    }

    /// The depth at which a uniform flow `q` runs on the slope.
    pub fn normal_depth(&self, q: f64, n: f64, slope: f64) -> Result<f64> {
        self.check()?;
        positive("flow rate", q)?;
        let g = |y: f64| self.flow(y, n, slope).map(|f| f.q - q).unwrap_or(f64::NAN);
        brent(g, 1e-6, 1e3, 1e-13)
    }

    /// The critical depth, where the Froude number is one.
    pub fn critical_depth(&self, q: f64) -> Result<f64> {
        self.check()?;
        positive("flow rate", q)?;
        let g = |y: f64| {
            let a = (self.width + self.side_slope * y) * y;
            let t = self.width + 2.0 * self.side_slope * y;
            q * q * t / (G0 * a.powi(3)) - 1.0
        };
        brent(g, 1e-6, 1e3, 1e-13)
    }

    /// Specific energy `y + V²/2g` at depth `y`, m.
    pub fn specific_energy(&self, q: f64, y: f64) -> Result<f64> {
        self.check()?;
        positive("flow rate", q)?;
        positive("depth", y)?;
        let a = (self.width + self.side_slope * y) * y;
        let v = q / a;
        Ok(y + v * v / (2.0 * G0))
    }
}

/// The depth after a hydraulic jump in a rectangular channel (Bélanger), from the depth `y1`
/// before it and its Froude number (`> 1`).
pub fn conjugate_depth(y1: f64, froude1: f64) -> Result<f64> {
    positive("depth", y1)?;
    if !froude1.is_finite() || froude1 <= 1.0 {
        return domain(format!(
            "a hydraulic jump needs a Froude number above 1, got {froude1}"
        ));
    }
    Ok(0.5 * y1 * ((1.0 + 8.0 * froude1 * froude1).sqrt() - 1.0))
}

/// Head lost in a hydraulic jump in a rectangular channel, `(y₂ − y₁)³ / (4 y₁ y₂)`, m.
pub fn jump_head_loss(y1: f64, y2: f64) -> Result<f64> {
    positive("depth", y1)?;
    positive("depth", y2)?;
    if y2 <= y1 {
        return domain("the downstream depth must exceed the upstream depth");
    }
    Ok((y2 - y1).powi(3) / (4.0 * y1 * y2))
}

/// Speed of a pressure wave in a liquid-filled elastic pipe (Korteweg):
/// `a = √(K/ρ / (1 + K D / (E e)))`, m/s.
pub fn wave_speed(
    bulk_modulus: f64,
    rho: f64,
    diameter: f64,
    wall: f64,
    young: f64,
) -> Result<f64> {
    positive("bulk modulus", bulk_modulus)?;
    positive("density", rho)?;
    positive("diameter", diameter)?;
    positive("wall thickness", wall)?;
    positive("Young's modulus", young)?;
    Ok((bulk_modulus / rho / (1.0 + bulk_modulus * diameter / (young * wall))).sqrt())
}

/// Joukowsky surge pressure for a velocity change `dv` (m/s): `Δp = ρ a Δv`, Pa.
pub fn joukowsky(rho: f64, wave_speed: f64, dv: f64) -> Result<f64> {
    positive("density", rho)?;
    positive("wave speed", wave_speed)?;
    if !dv.is_finite() {
        return domain("the velocity change must be finite");
    }
    Ok(rho * wave_speed * dv)
}

/// The time a pressure wave takes to run to the end of the pipe and back, `2 L/a`, s. A valve
/// closing faster than this gives the full Joukowsky surge.
pub fn critical_closure_time(length: f64, wave_speed: f64) -> Result<f64> {
    positive("length", length)?;
    positive("wave speed", wave_speed)?;
    Ok(2.0 * length / wave_speed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluids::water;

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol * b.abs().max(1e-300),
            "{a} vs {b} (relative tolerance {tol})"
        );
    }

    #[test]
    fn colebrook_matches_the_moody_chart_and_its_limits() {
        // Smooth pipe at Re 1e5: Colebrook gives 0.0180.
        close(colebrook(1.0e5, 0.0).unwrap(), 0.0180, 5e-3);
        // Fully rough, e/D = 0.01: 1/sqrt(f) = -2 log10(0.01/3.7) -> f = 0.0379.
        close(colebrook(1.0e8, 0.01).unwrap(), 0.0379, 3e-3);
        // Re 1e5, e/D 0.001: 0.0222 on the Moody chart.
        close(colebrook(1.0e5, 0.001).unwrap(), 0.0222, 5e-3);
        assert!(colebrook(1.0e5, 0.2).is_err());
        assert!(colebrook(-1.0, 0.0).is_err());
    }

    #[test]
    fn explicit_formulas_follow_colebrook() {
        for (re, rr) in [(1.0e4, 0.0), (1.0e5, 0.001), (1.0e6, 0.01), (5.0e6, 1e-5)] {
            let c = colebrook(re, rr).unwrap();
            close(haaland(re, rr).unwrap(), c, 0.02);
            close(churchill(re, rr).unwrap(), c, 0.03);
        }
    }

    #[test]
    fn churchill_is_sixty_four_over_re_when_laminar() {
        for re in [100.0, 500.0, 1500.0] {
            close(churchill(re, 0.001).unwrap(), 64.0 / re, 5e-3);
        }
        close(friction_factor(1000.0, 0.01).unwrap(), 0.064, 1e-12);
        // Across the transition the factor stays between its neighbours.
        let lo = friction_factor(2299.0, 0.001).unwrap();
        let mid = friction_factor(3000.0, 0.001).unwrap();
        let hi = friction_factor(4000.0, 0.001).unwrap();
        assert!(mid > hi * 0.8 && mid < lo * 1.6, "{lo} {mid} {hi}");
    }

    #[test]
    fn a_water_main_loses_the_darcy_weisbach_pressure() {
        let w = water(293.15).unwrap();
        // 100 m of 0.1 m commercial steel carrying 10 L/s.
        let pipe = Pipe {
            diameter: 0.1,
            length: 100.0,
            roughness: 4.5e-5,
            k_minor: 0.0,
        };
        let l = pipe.loss(0.010, &w).unwrap();
        close(l.velocity, 0.010 / (PI * 0.0025), 1e-12);
        assert_eq!(l.regime, Regime::Turbulent);
        close(
            l.dp_friction,
            l.f * 1000.0 * 0.5 * w.density * l.velocity.powi(2),
            1e-12,
        );
        close(l.head, l.dp / (w.density * G0), 1e-12);
        // 1/sqrt(f) = -2 log10(4.5e-4/3.7 + 2.51/(1.27e5 sqrt(f))) -> f = 0.0195 at Re 1.27e5, e/D 4.5e-4.
        close(l.f, 0.0195, 1e-2);
        assert_eq!(pipe.loss(0.0, &w).unwrap().dp, 0.0);
        assert!(pipe.loss(-1.0, &w).is_err());
    }

    #[test]
    fn minor_losses_add_the_velocity_head() {
        let w = water(293.15).unwrap();
        let pipe = Pipe {
            diameter: 0.05,
            length: 1.0,
            roughness: 0.0,
            k_minor: 2.5,
        };
        let l = pipe.loss(0.004, &w).unwrap();
        close(
            l.dp_minor,
            2.5 * 0.5 * w.density * l.velocity.powi(2),
            1e-12,
        );
        close(l.dp, l.dp_friction + l.dp_minor, 1e-12);
        close(sudden_expansion(0.5).unwrap(), 0.5625, 1e-12);
        close(sudden_contraction(0.5).unwrap(), 0.375, 1e-12);
        assert!(sudden_expansion(1.5).is_err());
    }

    #[test]
    fn flow_and_diameter_sizing_invert_the_loss() {
        let w = water(293.15).unwrap();
        let pipe = Pipe {
            diameter: 0.08,
            length: 250.0,
            roughness: 4.5e-5,
            k_minor: 4.0,
        };
        let q = 0.0123;
        let dp = pipe.loss(q, &w).unwrap().dp;
        close(pipe.flow_for_pressure_drop(dp, &w).unwrap(), q, 1e-8);
        close(
            diameter_for_pressure_drop(q, dp, 250.0, 4.5e-5, 4.0, &w).unwrap(),
            0.08,
            1e-8,
        );
        assert_eq!(pipe.flow_for_pressure_drop(0.0, &w).unwrap(), 0.0);
        // Hagen–Poiseuille: laminar flow in a thin pipe, Q = pi D^4 dp / (128 mu L).
        let thin = Pipe {
            diameter: 0.01,
            length: 2.0,
            roughness: 0.0,
            k_minor: 0.0,
        };
        let dp = 40.0; // keeps Re near 600, well inside the laminar range
        let expect = PI * 0.01f64.powi(4) * dp / (128.0 * w.viscosity * 2.0);
        close(thin.flow_for_pressure_drop(dp, &w).unwrap(), expect, 1e-6);
        assert!(diameter_for_pressure_drop(1.0, 1.0e-3, 1000.0, 4.5e-5, 0.0, &w).is_err());
    }

    #[test]
    fn parallel_pipes_share_the_drop_and_the_flow() {
        let w = water(293.15).unwrap();
        let a = Pipe {
            diameter: 0.1,
            length: 100.0,
            roughness: 4.5e-5,
            k_minor: 0.0,
        };
        let split = parallel_split(&[a, a], 0.02, &w).unwrap();
        close(split.flows.iter().sum::<f64>(), 0.02, 1e-9);
        // Two identical branches share equally.
        close(split.flows.first().copied().unwrap_or(0.0), 0.01, 1e-6);
        // A smaller second branch carries less, at the same drop.
        let b = Pipe {
            diameter: 0.05,
            ..a
        };
        let s = parallel_split(&[a, b], 0.02, &w).unwrap();
        let (qa, qb) = (s.flows[0], s.flows[1]);
        assert!(qa > qb);
        close(a.loss(qa, &w).unwrap().dp, s.dp, 1e-6);
        close(b.loss(qb, &w).unwrap().dp, s.dp, 1e-6);
        assert!(parallel_split(&[], 0.02, &w).is_err());
    }

    #[test]
    fn a_pump_meets_its_system_at_the_analytic_point() {
        // Pump: H = 40 - 2000 Q^2; system: H = 10 + 3000 Q^2 -> Q = sqrt(30/5000).
        let op =
            operating_point(|q| 40.0 - 2000.0 * q * q, |q| 10.0 + 3000.0 * q * q, 1.0).unwrap();
        close(op.q, (30.0f64 / 5000.0).sqrt(), 1e-9);
        close(op.head, 40.0 - 2000.0 * op.q * op.q, 1e-12);
        // A static lift above the shut-off head has no solution.
        assert!(operating_point(|q| 5.0 - q, |q| 10.0 + q, 1.0).is_err());
    }

    #[test]
    fn orifice_flow_follows_the_iso_form() {
        let q = orifice_flow(0.61, 0.05, 0.1, 50_000.0, 1000.0).unwrap();
        let a = PI * 0.05f64.powi(2) / 4.0;
        close(q, 0.61 * a * 10.0 / (1.0f64 - 0.0625).sqrt(), 1e-12);
        assert!(orifice_flow(0.61, 0.12, 0.1, 50_000.0, 1000.0).is_err());
    }

    #[test]
    fn manning_normal_and_critical_depths() {
        let ch = Section {
            width: 3.0,
            side_slope: 0.0,
        };
        let f = ch.flow(1.0, 0.013, 0.001).unwrap();
        close(f.area, 3.0, 1e-12);
        close(f.perimeter, 5.0, 1e-12);
        close(
            f.velocity,
            0.6f64.powf(2.0 / 3.0) * 0.001f64.sqrt() / 0.013,
            1e-12,
        );
        close(ch.normal_depth(f.q, 0.013, 0.001).unwrap(), 1.0, 1e-9);
        // Rectangular critical depth: (q^2/g)^(1/3), q = Q/b.
        let yc = ch.critical_depth(6.0).unwrap();
        close(yc, (4.0f64 / G0).powf(1.0 / 3.0), 1e-9);
        // The flow of 6 m³/s through 3 m of width at yc has a Froude number of one.
        close(6.0 / (3.0 * yc) / (G0 * yc).sqrt(), 1.0, 1e-9);
        // Critical depth minimises the specific energy: 1.5 yc.
        close(ch.specific_energy(6.0, yc).unwrap(), 1.5 * yc, 1e-6);
        // A trapezoid is wider at the top and carries more at the same depth.
        let trap = Section {
            width: 3.0,
            side_slope: 1.5,
        };
        assert!(trap.flow(1.0, 0.013, 0.001).unwrap().q > f.q);
        assert!(ch.flow(0.0, 0.013, 0.001).is_err());
    }

    #[test]
    fn the_hydraulic_jump_conserves_momentum() {
        let y2 = conjugate_depth(0.5, 3.0).unwrap();
        close(y2, 0.25 * (73.0f64.sqrt() - 1.0), 1e-12);
        // Momentum per unit width: q V1 + g y1^2/2 = q V2 + g y2^2/2 with V1 = Fr sqrt(g y1).
        let v1 = 3.0 * (G0 * 0.5).sqrt();
        let q = v1 * 0.5;
        let v2 = q / y2;
        close(q * v1 + G0 * 0.25 / 2.0, q * v2 + G0 * y2 * y2 / 2.0, 1e-9);
        // Energy loss equals the drop in specific energy.
        let e1 = 0.5 + v1 * v1 / (2.0 * G0);
        let e2 = y2 + v2 * v2 / (2.0 * G0);
        close(jump_head_loss(0.5, y2).unwrap(), e1 - e2, 1e-9);
        assert!(conjugate_depth(0.5, 0.8).is_err());
        assert!(jump_head_loss(1.0, 0.5).is_err());
    }

    #[test]
    fn water_hammer_follows_joukowsky_and_korteweg() {
        // Water in a steel pipe: K = 2.19 GPa, D = 0.5 m, e = 10 mm, E = 200 GPa.
        let a = wave_speed(2.19e9, 1000.0, 0.5, 0.01, 200.0e9).unwrap();
        close(
            a,
            (2.19e6f64 / (1.0 + 2.19e9 * 0.5 / (200.0e9 * 0.01))).sqrt(),
            1e-12,
        );
        close(a, 1189.6, 1e-3);
        // A rigid pipe approaches the free-field speed sqrt(K/rho) = 1480 m/s.
        close(
            wave_speed(2.19e9, 1000.0, 0.5, 100.0, 200.0e9).unwrap(),
            1479.9,
            1e-3,
        );
        close(joukowsky(1000.0, a, 2.0).unwrap(), 1000.0 * a * 2.0, 1e-12);
        close(critical_closure_time(1000.0, a).unwrap(), 2000.0 / a, 1e-12);
        assert!(joukowsky(-1.0, a, 1.0).is_err());
    }
}
