// SPDX-License-Identifier: GPL-3.0-or-later
//! Heat transfer: convection correlations, fins, thermal resistances, transient conduction,
//! radiation and heat exchangers.
//!
//! The correlations are the ones every textbook (Incropera, Çengel, Bejan) lists; each function
//! names its source and its validity range and refuses inputs far outside it. All quantities
//! are SI.

use crate::solve::{brent, erf};
use crate::{Result, domain, finite, no_solution, non_negative, positive};
use std::f64::consts::PI;

/// Stefan–Boltzmann constant, W/(m² K⁴).
pub const SIGMA: f64 = 5.670_374_419e-8;

/// A correlation result: the Nusselt number and the heat transfer coefficient it implies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Convection {
    /// Nusselt number `h L / k`.
    pub nu: f64,
    /// Heat transfer coefficient `h`, W/(m² K).
    pub h: f64,
}

fn convection(nu: f64, k: f64, length: f64) -> Convection {
    Convection {
        nu,
        h: nu * k / length,
    }
}

fn check_flow(re: f64, pr: f64, k: f64, length: f64) -> Result<()> {
    positive("Reynolds number", re)?;
    positive("Prandtl number", pr)?;
    positive("conductivity", k)?;
    positive("length", length)?;
    Ok(())
}

// ----------------------------------------------------------------------------------------
// Forced convection, external
// ----------------------------------------------------------------------------------------

/// The Reynolds number where a flat-plate boundary layer is taken to turn turbulent.
pub const RE_CRITICAL_PLATE: f64 = 5.0e5;

/// Average Nusselt number over a flat plate of length `l` (isothermal wall): laminar
/// `0.664 Re^½ Pr^⅓` below `5e5`, and the mixed laminar-turbulent
/// `(0.037 Re^0.8 − 871) Pr^⅓` above (`0.6 <= Pr <= 60`).
pub fn flat_plate(re_l: f64, pr: f64, k: f64, l: f64) -> Result<Convection> {
    check_flow(re_l, pr, k, l)?;
    if !(0.5..=100.0).contains(&pr) {
        return domain(format!(
            "the flat-plate correlations hold for 0.6 <= Pr <= 60, got {pr}"
        ));
    }
    let nu = if re_l <= RE_CRITICAL_PLATE {
        0.664 * re_l.sqrt() * pr.cbrt()
    } else {
        (0.037 * re_l.powf(0.8) - 871.0) * pr.cbrt()
    };
    Ok(convection(nu, k, l))
}

/// Local Nusselt number at distance `x` from the leading edge: `0.332 Re_x^½ Pr^⅓` (laminar) or
/// `0.0296 Re_x^0.8 Pr^⅓` (turbulent).
pub fn flat_plate_local(re_x: f64, pr: f64, k: f64, x: f64) -> Result<Convection> {
    check_flow(re_x, pr, k, x)?;
    let nu = if re_x <= RE_CRITICAL_PLATE {
        0.332 * re_x.sqrt() * pr.cbrt()
    } else {
        0.0296 * re_x.powf(0.8) * pr.cbrt()
    };
    Ok(convection(nu, k, x))
}

/// Churchill–Bernstein correlation for a cylinder in cross flow, average over the
/// circumference (`Re Pr > 0.2`), based on the diameter `d`.
pub fn cylinder_cross_flow(re_d: f64, pr: f64, k: f64, d: f64) -> Result<Convection> {
    check_flow(re_d, pr, k, d)?;
    if re_d * pr <= 0.2 {
        return domain(format!(
            "Churchill–Bernstein needs Re Pr > 0.2, got {}",
            re_d * pr
        ));
    }
    let a = 0.62 * re_d.sqrt() * pr.cbrt() / (1.0 + (0.4 / pr).powf(2.0 / 3.0)).powf(0.25);
    let b = (1.0 + (re_d / 282_000.0).powf(5.0 / 8.0)).powf(4.0 / 5.0);
    Ok(convection(0.3 + a * b, k, d))
}

/// Whitaker's correlation for a sphere (`3.5 < Re < 8e4`, `0.7 < Pr < 380`); `mu_ratio` is the
/// free-stream to wall viscosity ratio (1 when the fluid properties barely change).
pub fn sphere(re_d: f64, pr: f64, mu_ratio: f64, k: f64, d: f64) -> Result<Convection> {
    check_flow(re_d, pr, k, d)?;
    positive("viscosity ratio", mu_ratio)?;
    if !(3.5..=8.0e4).contains(&re_d) {
        return domain(format!(
            "Whitaker's sphere correlation holds for 3.5 < Re < 8e4, got {re_d}"
        ));
    }
    let nu = 2.0
        + (0.4 * re_d.sqrt() + 0.06 * re_d.powf(2.0 / 3.0)) * pr.powf(0.4) * mu_ratio.powf(0.25);
    Ok(convection(nu, k, d))
}

// ----------------------------------------------------------------------------------------
// Forced convection, internal
// ----------------------------------------------------------------------------------------

/// The Reynolds number below which a pipe flow is laminar.
pub const RE_CRITICAL_PIPE: f64 = 2300.0;

/// Whether the fluid is being heated or cooled by the wall (the Dittus–Boelter exponent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The wall is hotter than the fluid.
    Heating,
    /// The wall is colder than the fluid.
    Cooling,
}

/// Dittus–Boelter: `Nu = 0.023 Re^0.8 Pr^n` (`n = 0.4` heating, `0.3` cooling), for fully developed
/// turbulent flow in smooth pipes (`Re > 1e4`, `0.6 <= Pr <= 160`, `L/D > 10`).
pub fn dittus_boelter(re_d: f64, pr: f64, dir: Direction, k: f64, d: f64) -> Result<Convection> {
    check_flow(re_d, pr, k, d)?;
    if re_d < 1.0e4 {
        return domain(format!(
            "Dittus–Boelter needs Re >= 1e4, got {re_d}; try Gnielinski"
        ));
    }
    let n = match dir {
        Direction::Heating => 0.4,
        Direction::Cooling => 0.3,
    };
    Ok(convection(0.023 * re_d.powf(0.8) * pr.powf(n), k, d))
}

/// Petukhov's friction factor for a smooth pipe, `(0.790 ln Re − 1.64)^-2` (Darcy).
#[must_use]
pub fn petukhov_friction(re_d: f64) -> f64 {
    (0.790 * re_d.ln() - 1.64).powi(-2)
}

/// Gnielinski's correlation for turbulent flow in a smooth pipe
/// (`3000 <= Re <= 5e6`, `0.5 <= Pr <= 2000`), with Petukhov's friction factor.
pub fn gnielinski(re_d: f64, pr: f64, k: f64, d: f64) -> Result<Convection> {
    check_flow(re_d, pr, k, d)?;
    if !(3000.0..=5.0e6).contains(&re_d) {
        return domain(format!(
            "Gnielinski holds for 3000 <= Re <= 5e6, got {re_d}"
        ));
    }
    let f = petukhov_friction(re_d);
    let nu = (f / 8.0) * (re_d - 1000.0) * pr
        / (1.0 + 12.7 * (f / 8.0).sqrt() * (pr.powf(2.0 / 3.0) - 1.0));
    Ok(convection(nu, k, d))
}

/// The Reynolds number, on the hydraulic diameter, up to which the flow in a duct stays laminar.
pub const DUCT_LAMINAR: f64 = 2300.0;

/// What a smooth duct does once its flow has settled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DuctReference {
    /// The Nusselt number on the hydraulic diameter; none for a Prandtl number outside the
    /// correlation's range.
    pub nusselt: Option<f64>,
    /// Darcy's friction factor.
    pub friction: f64,
    /// Whether these are exact, for laminar flow, or a fit to measurements.
    pub exact: bool,
}

/// The settled heat transfer and friction of a smooth duct, a round pipe or the space between two
/// wide plates, whose wall is at one temperature or gives one heat flux: Shah and London's (1978)
/// exact laminar values, and Gnielinski's and Petukhov's correlations for turbulent flow. Between
/// Reynolds numbers of 2300 and 3000 the flow is neither and there is nothing to compare with.
#[must_use]
pub fn settled_duct(re_d: f64, pr: f64, round: bool, wall: WallCondition) -> Option<DuctReference> {
    if re_d >= 3000.0 {
        return Some(DuctReference {
            // The fit was made to 0.5 <= Pr <= 2000: a liquid metal is far below it.
            nusselt: gnielinski(re_d, pr, 1.0, 1.0)
                .ok()
                .filter(|_| (0.5..=2000.0).contains(&pr))
                .map(|c| c.nu),
            friction: petukhov_friction(re_d),
            exact: false,
        });
    }
    if !(re_d > 0.0 && re_d < DUCT_LAMINAR) {
        return None;
    }
    let (nusselt, constant) = match (round, wall) {
        (true, WallCondition::ConstantTemperature) => (3.657, 64.0),
        (true, WallCondition::ConstantFlux) => (4.364, 64.0),
        (false, WallCondition::ConstantTemperature) => (7.541, 96.0),
        (false, WallCondition::ConstantFlux) => (8.235, 96.0),
    };
    Some(DuctReference {
        nusselt: Some(nusselt),
        friction: constant / re_d,
        exact: true,
    })
}

/// Boundary condition of a laminar pipe flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallCondition {
    /// Uniform wall temperature (`Nu = 3.66` fully developed).
    ConstantTemperature,
    /// Uniform wall heat flux (`Nu = 4.36` fully developed).
    ConstantFlux,
}

/// Laminar flow in a circular pipe of length `l`: the fully developed value, and for a constant
/// wall temperature the Hausen entry-length average
/// `3.66 + 0.0668 Gz/(1 + 0.04 Gz^⅔)` with `Gz = (D/L) Re Pr`.
pub fn laminar_pipe(
    re_d: f64,
    pr: f64,
    wall: WallCondition,
    l: f64,
    k: f64,
    d: f64,
) -> Result<Convection> {
    check_flow(re_d, pr, k, d)?;
    positive("pipe length", l)?;
    if re_d > RE_CRITICAL_PIPE {
        return domain(format!("laminar pipe flow needs Re <= 2300, got {re_d}"));
    }
    let nu = match wall {
        WallCondition::ConstantFlux => 4.36,
        WallCondition::ConstantTemperature => {
            let gz = d / l * re_d * pr;
            3.66 + 0.0668 * gz / (1.0 + 0.04 * gz.powf(2.0 / 3.0))
        }
    };
    Ok(convection(nu, k, d))
}

// ----------------------------------------------------------------------------------------
// Natural convection
// ----------------------------------------------------------------------------------------

/// Rayleigh number `g β ΔT L³ /(ν α)` for a fluid with expansion coefficient `beta` (1/K).
pub fn rayleigh(beta: f64, delta_t: f64, l: f64, nu: f64, alpha: f64) -> Result<f64> {
    positive("expansion coefficient", beta)?;
    finite("temperature difference", delta_t)?;
    positive("length", l)?;
    positive("kinematic viscosity", nu)?;
    positive("thermal diffusivity", alpha)?;
    Ok(9.806_65 * beta * delta_t.abs() * l.powi(3) / (nu * alpha))
}

/// Churchill–Chu for a vertical plate of height `l`, all `Ra`:
/// `(0.825 + 0.387 Ra^⅙ /(1 + (0.492/Pr)^(9/16))^(8/27))²`.
pub fn vertical_plate(ra: f64, pr: f64, k: f64, l: f64) -> Result<Convection> {
    check_flow(ra, pr, k, l)?;
    let g = 0.387 * ra.powf(1.0 / 6.0) / (1.0 + (0.492 / pr).powf(9.0 / 16.0)).powf(8.0 / 27.0);
    Ok(convection((0.825 + g).powi(2), k, l))
}

/// Churchill–Chu for a long horizontal cylinder of diameter `d` (`Ra <= 1e12`):
/// `(0.60 + 0.387 Ra^⅙ /(1 + (0.559/Pr)^(9/16))^(8/27))²`.
pub fn horizontal_cylinder(ra: f64, pr: f64, k: f64, d: f64) -> Result<Convection> {
    check_flow(ra, pr, k, d)?;
    if ra > 1.0e12 {
        return domain(format!(
            "the horizontal-cylinder correlation holds for Ra <= 1e12, got {ra}"
        ));
    }
    let g = 0.387 * ra.powf(1.0 / 6.0) / (1.0 + (0.559 / pr).powf(9.0 / 16.0)).powf(8.0 / 27.0);
    Ok(convection((0.60 + g).powi(2), k, d))
}

/// Which way a horizontal plate faces its heat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlateFacing {
    /// Hot surface up or cold surface down: the fluid rises freely.
    Free,
    /// Hot surface down or cold surface up: the fluid is trapped.
    Trapped,
}

/// McAdams' correlations for a horizontal plate with characteristic length `l = A/P`.
pub fn horizontal_plate(
    ra: f64,
    facing: PlateFacing,
    pr: f64,
    k: f64,
    l: f64,
) -> Result<Convection> {
    check_flow(ra, pr, k, l)?;
    let nu = match facing {
        PlateFacing::Free if ra < 1.0e7 => 0.54 * ra.powf(0.25),
        PlateFacing::Free => 0.15 * ra.powf(1.0 / 3.0),
        PlateFacing::Trapped => 0.27 * ra.powf(0.25),
    };
    if !(1.0e4..=1.0e11).contains(&ra) {
        return domain(format!(
            "the horizontal-plate correlations hold for 1e4 <= Ra <= 1e11, got {ra}"
        ));
    }
    Ok(convection(nu, k, l))
}

// ----------------------------------------------------------------------------------------
// Fins
// ----------------------------------------------------------------------------------------

/// A straight fin of uniform section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fin {
    /// Conductivity, W/(m K).
    pub k: f64,
    /// Convection coefficient, W/(m² K).
    pub h: f64,
    /// Cross-section area, m².
    pub area: f64,
    /// Perimeter, m.
    pub perimeter: f64,
    /// Length from base to tip, m.
    pub length: f64,
}

/// How the tip of a fin loses heat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tip {
    /// No heat leaves through the tip.
    Adiabatic,
    /// Convection from the tip with coefficient `h` (usually the fin's own).
    Convective(f64),
    /// The tip is held at a temperature excess `theta_l` over the fluid.
    Prescribed(f64),
    /// A fin so long its tip is at the fluid temperature.
    Infinite,
}

/// The heat a fin loses and how well it does it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FinResult {
    /// The fin parameter `m = √(hP/kA)`, 1/m.
    pub m: f64,
    /// Heat lost through the base, W.
    pub heat: f64,
    /// Efficiency: heat over the heat of an isothermal fin at the base temperature.
    pub efficiency: f64,
    /// Effectiveness: heat over the heat the bare base area would lose, `q/(h A θb)`.
    pub effectiveness: f64,
    /// Temperature excess over the fluid at the tip, as a fraction of the base excess.
    pub tip_ratio: f64,
}

impl Fin {
    fn check(&self) -> Result<()> {
        positive("conductivity", self.k)?;
        positive("convection coefficient", self.h)?;
        positive("fin cross-section", self.area)?;
        positive("fin perimeter", self.perimeter)?;
        positive("fin length", self.length)?;
        Ok(())
    }

    /// The fin parameter `m`.
    pub fn m(&self) -> Result<f64> {
        self.check()?;
        Ok((self.h * self.perimeter / (self.k * self.area)).sqrt())
    }

    /// Heat and efficiency of the fin whose base is `theta_b` kelvin above the fluid.
    pub fn analyse(&self, theta_b: f64, tip: Tip) -> Result<FinResult> {
        self.check()?;
        non_negative("base temperature excess", theta_b.abs())?;
        let m = self.m()?;
        let ml = m * self.length;
        let root = (self.h * self.perimeter * self.k * self.area).sqrt();
        let (heat_unit, tip_ratio) = match tip {
            Tip::Adiabatic => (root * ml.tanh(), 1.0 / ml.cosh()),
            Tip::Infinite => (root, 0.0),
            Tip::Convective(h_tip) => {
                positive("tip convection coefficient", h_tip)?;
                let g = h_tip / (m * self.k);
                let (s, c) = (ml.sinh(), ml.cosh());
                (root * (s + g * c) / (c + g * s), 1.0 / (c + g * s))
            }
            Tip::Prescribed(theta_l) => {
                let ratio = theta_l / theta_b;
                let (s, c) = (ml.sinh(), ml.cosh());
                (root * (c - ratio) / s, ratio)
            }
        };
        let heat = heat_unit * theta_b;
        let ideal = self.h * self.perimeter * self.length * theta_b;
        Ok(FinResult {
            m,
            heat,
            efficiency: heat / ideal,
            effectiveness: heat / (self.h * self.area * theta_b),
            tip_ratio,
        })
    }

    /// The temperature excess over the fluid at distance `x` from the base (adiabatic tip), K.
    pub fn temperature_excess(&self, theta_b: f64, x: f64) -> Result<f64> {
        let m = self.m()?;
        if !(0.0..=self.length).contains(&x) {
            return domain(format!(
                "the position must lie along the fin, 0 to {} m",
                self.length
            ));
        }
        Ok(theta_b * (m * (self.length - x)).cosh() / (m * self.length).cosh())
    }
}

/// Efficiency of a straight fin with an adiabatic tip, `tanh(mL)/(mL)`.
pub fn fin_efficiency(ml: f64) -> Result<f64> {
    positive("m L", ml)?;
    Ok(ml.tanh() / ml)
}

// ----------------------------------------------------------------------------------------
// Resistances
// ----------------------------------------------------------------------------------------

/// Conduction resistance of a plane wall of thickness `l`, K/W.
pub fn wall_resistance(l: f64, k: f64, a: f64) -> Result<f64> {
    positive("thickness", l)?;
    positive("conductivity", k)?;
    positive("area", a)?;
    Ok(l / (k * a))
}

/// Conduction resistance of a cylindrical shell of length `l` between radii `r1 < r2`, K/W.
pub fn cylinder_resistance(r1: f64, r2: f64, k: f64, l: f64) -> Result<f64> {
    positive("inner radius", r1)?;
    positive("conductivity", k)?;
    positive("length", l)?;
    if r2 <= r1 {
        return domain("the outer radius must be larger than the inner one");
    }
    Ok((r2 / r1).ln() / (2.0 * PI * k * l))
}

/// Conduction resistance of a spherical shell between radii `r1 < r2`, K/W.
pub fn sphere_resistance(r1: f64, r2: f64, k: f64) -> Result<f64> {
    positive("inner radius", r1)?;
    positive("conductivity", k)?;
    if r2 <= r1 {
        return domain("the outer radius must be larger than the inner one");
    }
    Ok((1.0 / r1 - 1.0 / r2) / (4.0 * PI * k))
}

/// Convection resistance `1/(h A)`, K/W.
pub fn convection_resistance(h: f64, a: f64) -> Result<f64> {
    positive("convection coefficient", h)?;
    positive("area", a)?;
    Ok(1.0 / (h * a))
}

/// The radiation heat transfer coefficient to large surroundings, `ε σ (Ts + Tsur)(Ts² + Tsur²)`.
pub fn radiation_coefficient(emissivity: f64, t_surface: f64, t_surroundings: f64) -> Result<f64> {
    emissivity_ok(emissivity)?;
    positive("surface temperature", t_surface)?;
    positive("surroundings temperature", t_surroundings)?;
    Ok(emissivity
        * SIGMA
        * (t_surface + t_surroundings)
        * (t_surface.powi(2) + t_surroundings.powi(2)))
}

/// The outer radius beyond which more insulation on a cylinder helps, `k/h` (m).
pub fn critical_insulation_radius(k_insulation: f64, h: f64) -> Result<f64> {
    positive("insulation conductivity", k_insulation)?;
    positive("convection coefficient", h)?;
    Ok(k_insulation / h)
}

/// Series resistance of a list of resistances in a path (K/W): their sum.
pub fn series(resistances: &[f64]) -> Result<f64> {
    let mut sum = 0.0;
    for &r in resistances {
        sum += non_negative("resistance", r)?;
    }
    Ok(sum)
}

/// Parallel resistance of paths (K/W).
pub fn parallel(resistances: &[f64]) -> Result<f64> {
    let mut conductance = 0.0;
    for &r in resistances {
        conductance += 1.0 / positive("resistance", r)?;
    }
    if conductance == 0.0 {
        return domain("a parallel network needs at least one resistance");
    }
    Ok(1.0 / conductance)
}

// ----------------------------------------------------------------------------------------
// Transient conduction
// ----------------------------------------------------------------------------------------

/// A body treated as one lump: Biot number, time constant and the temperature after `t` seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lumped {
    /// Biot number `h Lc / k` (the lump is sound when below 0.1).
    pub biot: f64,
    /// Time constant `ρ V c /(h A)`, s.
    pub tau: f64,
    /// Temperature at the requested time, K.
    pub temperature: f64,
}

/// Lumped-capacitance cooling or heating: a body of density `rho`, specific heat `c`, volume
/// `v` and surface `a` in fluid at `t_inf` (coefficient `h`, conductivity `k` for the Biot
/// number), started at `t_initial`, after `t` seconds.
#[allow(clippy::too_many_arguments)]
pub fn lumped(
    rho: f64,
    c: f64,
    v: f64,
    a: f64,
    h: f64,
    k: f64,
    t_initial: f64,
    t_inf: f64,
    t: f64,
) -> Result<Lumped> {
    positive("density", rho)?;
    positive("specific heat", c)?;
    positive("volume", v)?;
    positive("surface area", a)?;
    positive("convection coefficient", h)?;
    positive("conductivity", k)?;
    finite("initial temperature", t_initial)?;
    finite("fluid temperature", t_inf)?;
    non_negative("time", t)?;
    let tau = rho * v * c / (h * a);
    Ok(Lumped {
        biot: h * (v / a) / k,
        tau,
        temperature: t_inf + (t_initial - t_inf) * (-t / tau).exp(),
    })
}

/// Temperature at depth `x` after `t` seconds in a semi-infinite solid of diffusivity `alpha`
/// whose surface is suddenly held at `t_surface` (initially at `t_initial`).
pub fn semi_infinite_surface_temperature(
    alpha: f64,
    x: f64,
    t: f64,
    t_initial: f64,
    t_surface: f64,
) -> Result<f64> {
    positive("diffusivity", alpha)?;
    non_negative("depth", x)?;
    positive("time", t)?;
    Ok(t_surface + (t_initial - t_surface) * erf(x / (2.0 * (alpha * t).sqrt())))
}

/// Surface heat flux (W/m²) into a semi-infinite solid with a surface held at `t_surface`.
pub fn semi_infinite_flux(
    k: f64,
    alpha: f64,
    t: f64,
    t_initial: f64,
    t_surface: f64,
) -> Result<f64> {
    positive("conductivity", k)?;
    positive("diffusivity", alpha)?;
    positive("time", t)?;
    Ok(k * (t_surface - t_initial) / (PI * alpha * t).sqrt())
}

/// Shape for the one-term transient solutions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A plane wall of half-thickness `L`, convecting from both faces.
    PlaneWall,
    /// A sphere of radius `r`.
    Sphere,
}

/// The one-term solution of transient conduction with surface convection: the dimensionless
/// temperature `θ* = (T − T∞)/(Ti − T∞)` at the centre and at the relative position `x_star`
/// (`x/L` or `r/r0`) after Fourier number `fo = α t / L²`, valid for `fo > 0.2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OneTerm {
    /// First root `ζ1` of the characteristic equation.
    pub zeta1: f64,
    /// Coefficient `C1`.
    pub c1: f64,
    /// Dimensionless temperature at the centre.
    pub centre: f64,
    /// Dimensionless temperature at `x_star`.
    pub at: f64,
}

/// The one-term transient solution for Biot number `bi`.
pub fn one_term(shape: Shape, bi: f64, fo: f64, x_star: f64) -> Result<OneTerm> {
    positive("Biot number", bi)?;
    positive("Fourier number", fo)?;
    if !(0.0..=1.0).contains(&x_star) {
        return domain("the relative position must lie between 0 and 1");
    }
    if fo < 0.2 {
        return domain(format!(
            "the one-term solution holds for Fo >= 0.2, got {fo}; the series needs more terms"
        ));
    }
    let (zeta1, c1, profile): (f64, f64, fn(f64, f64) -> f64) = match shape {
        Shape::PlaneWall => {
            // ζ tan ζ = Bi, ζ in (0, π/2).
            let z = brent(|z| z * z.tan() - bi, 1e-12, PI / 2.0 - 1e-12, 1e-14)?;
            (z, 4.0 * z.sin() / (2.0 * z + (2.0 * z).sin()), |z, x| {
                (z * x).cos()
            })
        }
        Shape::Sphere => {
            // 1 - ζ cot ζ = Bi, ζ in (0, π).
            let z = brent(|z| 1.0 - z / z.tan() - bi, 1e-9, PI - 1e-12, 1e-14)?;
            (
                z,
                4.0 * (z.sin() - z * z.cos()) / (2.0 * z - (2.0 * z).sin()),
                |z, x| {
                    if z * x < 1e-9 {
                        1.0
                    } else {
                        (z * x).sin() / (z * x)
                    }
                },
            )
        }
    };
    let decay = c1 * (-zeta1 * zeta1 * fo).exp();
    Ok(OneTerm {
        zeta1,
        c1,
        centre: decay,
        at: decay * profile(zeta1, x_star),
    })
}

// ----------------------------------------------------------------------------------------
// Radiation
// ----------------------------------------------------------------------------------------

fn emissivity_ok(e: f64) -> Result<f64> {
    if e.is_finite() && e > 0.0 && e <= 1.0 {
        Ok(e)
    } else {
        domain(format!(
            "an emissivity is between 0 (excluded) and 1, got {e}"
        ))
    }
}

/// Emissive power of a black surface, `σ T⁴`, W/m².
pub fn blackbody_emissive_power(t: f64) -> Result<f64> {
    positive("temperature", t)?;
    Ok(SIGMA * t.powi(4))
}

/// Wavelength of peak blackbody emission (Wien), m.
pub fn wien_peak_wavelength(t: f64) -> Result<f64> {
    positive("temperature", t)?;
    Ok(2.897_771_955e-3 / t)
}

/// Net radiation from a small grey body to large surroundings, W/m².
pub fn radiation_to_surroundings(
    emissivity: f64,
    t_surface: f64,
    t_surroundings: f64,
) -> Result<f64> {
    emissivity_ok(emissivity)?;
    positive("surface temperature", t_surface)?;
    positive("surroundings temperature", t_surroundings)?;
    Ok(emissivity * SIGMA * (t_surface.powi(4) - t_surroundings.powi(4)))
}

/// Net radiation from surface 1 to surface 2 of a two-surface enclosure (grey, diffuse), W:
/// `σ (T1⁴ − T2⁴)/((1−ε1)/(ε1 A1) + 1/(A1 F12) + (1−ε2)/(ε2 A2))`. `f12` is the view factor
/// from 1 to 2 (1 for concentric spheres or cylinders and infinite parallel plates).
#[allow(clippy::too_many_arguments)]
pub fn enclosure_exchange(
    e1: f64,
    a1: f64,
    t1: f64,
    e2: f64,
    a2: f64,
    t2: f64,
    f12: f64,
) -> Result<f64> {
    emissivity_ok(e1)?;
    emissivity_ok(e2)?;
    positive("area 1", a1)?;
    positive("area 2", a2)?;
    positive("temperature 1", t1)?;
    positive("temperature 2", t2)?;
    positive("view factor", f12)?;
    if f12 > 1.0 {
        return domain("a view factor cannot exceed 1");
    }
    let r = (1.0 - e1) / (e1 * a1) + 1.0 / (a1 * f12) + (1.0 - e2) / (e2 * a2);
    Ok(SIGMA * (t1.powi(4) - t2.powi(4)) / r)
}

/// View factor between two coaxial parallel discs of radii `r1`, `r2` a distance `l` apart.
pub fn view_factor_coaxial_discs(r1: f64, r2: f64, l: f64) -> Result<f64> {
    positive("radius 1", r1)?;
    positive("radius 2", r2)?;
    positive("distance", l)?;
    let (ri, rj) = (r1 / l, r2 / l);
    let s = 1.0 + (1.0 + rj * rj) / (ri * ri);
    Ok(0.5 * (s - (s * s - 4.0 * (r2 / r1).powi(2)).sqrt()))
}

/// View factor between two identical, directly opposed rectangles of sides `a`, `b` a distance
/// `l` apart (the classic closed form).
pub fn view_factor_parallel_rectangles(a: f64, b: f64, l: f64) -> Result<f64> {
    positive("side a", a)?;
    positive("side b", b)?;
    positive("distance", l)?;
    let (x, y) = (a / l, b / l);
    let (x2, y2) = (x * x, y * y);
    let term = 0.5 * ((1.0 + x2) * (1.0 + y2) / (1.0 + x2 + y2)).ln()
        + x * (1.0 + y2).sqrt() * (x / (1.0 + y2).sqrt()).atan()
        + y * (1.0 + x2).sqrt() * (y / (1.0 + x2).sqrt()).atan()
        - x * x.atan()
        - y * y.atan();
    Ok(2.0 / (PI * x * y) * term)
}

// ----------------------------------------------------------------------------------------
// Heat exchangers
// ----------------------------------------------------------------------------------------

/// The flow arrangement of a heat exchanger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrangement {
    /// Both streams in the same direction.
    Parallel,
    /// Streams in opposite directions.
    Counter,
    /// Cross flow, both streams unmixed (Incropera's approximation).
    CrossUnmixed,
    /// One shell pass, two or more tube passes.
    ShellAndTube,
}

/// The effectiveness of an exchanger of `ntu` transfer units and capacity ratio `cr = Cmin/Cmax`.
pub fn effectiveness(arr: Arrangement, ntu: f64, cr: f64) -> Result<f64> {
    non_negative("NTU", ntu)?;
    if !(0.0..=1.0).contains(&cr) {
        return domain(format!("the capacity ratio is between 0 and 1, got {cr}"));
    }
    if ntu == 0.0 {
        return Ok(0.0);
    }
    Ok(match arr {
        Arrangement::Parallel => (1.0 - (-ntu * (1.0 + cr)).exp()) / (1.0 + cr),
        Arrangement::Counter => {
            if (cr - 1.0).abs() < 1e-12 {
                ntu / (1.0 + ntu)
            } else {
                (1.0 - (-ntu * (1.0 - cr)).exp()) / (1.0 - cr * (-ntu * (1.0 - cr)).exp())
            }
        }
        Arrangement::CrossUnmixed => {
            if cr == 0.0 {
                1.0 - (-ntu).exp()
            } else {
                1.0 - ((ntu.powf(0.22) / cr) * ((-cr * ntu.powf(0.78)).exp() - 1.0)).exp()
            }
        }
        Arrangement::ShellAndTube => {
            let w = (1.0 + cr * cr).sqrt();
            let e = (-ntu * w).exp();
            2.0 / (1.0 + cr + w * (1.0 + e) / (1.0 - e))
        }
    })
}

/// The performance of an exchanger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exchanger {
    /// Heat transferred, W.
    pub q: f64,
    /// Hot stream outlet temperature, K.
    pub t_hot_out: f64,
    /// Cold stream outlet temperature, K.
    pub t_cold_out: f64,
    /// Effectiveness `q/q_max`.
    pub effectiveness: f64,
    /// Number of transfer units `UA/Cmin`.
    pub ntu: f64,
    /// Capacity ratio `Cmin/Cmax`.
    pub cr: f64,
}

/// The ε–NTU rating of an exchanger of conductance `ua` (W/K) with hot and cold stream
/// capacity rates `c_hot`, `c_cold` (W/K) entering at `t_hot_in > t_cold_in`.
pub fn rate_exchanger(
    arr: Arrangement,
    c_hot: f64,
    c_cold: f64,
    ua: f64,
    t_hot_in: f64,
    t_cold_in: f64,
) -> Result<Exchanger> {
    positive("hot capacity rate", c_hot)?;
    positive("cold capacity rate", c_cold)?;
    non_negative("UA", ua)?;
    finite("hot inlet", t_hot_in)?;
    finite("cold inlet", t_cold_in)?;
    if t_hot_in <= t_cold_in {
        return domain("the hot stream must enter hotter than the cold one");
    }
    let (c_min, c_max) = (c_hot.min(c_cold), c_hot.max(c_cold));
    let cr = c_min / c_max;
    let ntu = ua / c_min;
    let eps = effectiveness(arr, ntu, cr)?;
    let q = eps * c_min * (t_hot_in - t_cold_in);
    Ok(Exchanger {
        q,
        t_hot_out: t_hot_in - q / c_hot,
        t_cold_out: t_cold_in + q / c_cold,
        effectiveness: eps,
        ntu,
        cr,
    })
}

/// The `UA` (W/K) an exchanger needs to reach effectiveness `eps` (the size for a duty).
pub fn ua_for_effectiveness(arr: Arrangement, c_hot: f64, c_cold: f64, eps: f64) -> Result<f64> {
    positive("hot capacity rate", c_hot)?;
    positive("cold capacity rate", c_cold)?;
    let (c_min, c_max) = (c_hot.min(c_cold), c_hot.max(c_cold));
    let cr = c_min / c_max;
    if !(eps > 0.0 && eps < 1.0) {
        return domain(format!("the effectiveness is between 0 and 1, got {eps}"));
    }
    let limit = effectiveness(arr, 1.0e6, cr)?;
    if eps >= limit {
        return no_solution(format!(
            "this arrangement cannot exceed an effectiveness of {limit:.4} at capacity ratio {cr:.3}"
        ));
    }
    let ntu = brent(
        |n| effectiveness(arr, n, cr).unwrap_or(f64::NAN) - eps,
        1e-12,
        1.0e6,
        1e-12,
    )?;
    Ok(ntu * c_min)
}

/// The log-mean temperature difference of terminal differences `dt1`, `dt2` (both `> 0`), K.
pub fn lmtd(dt1: f64, dt2: f64) -> Result<f64> {
    positive("first temperature difference", dt1)?;
    positive("second temperature difference", dt2)?;
    if (dt1 - dt2).abs() < 1e-9 * dt1.max(dt2) {
        Ok(0.5 * (dt1 + dt2))
    } else {
        Ok((dt1 - dt2) / (dt1 / dt2).ln())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settled_duct_is_exact_or_correlated_and_nothing_in_between() {
        use WallCondition::{ConstantFlux, ConstantTemperature};
        let pipe = settled_duct(1000.0, 0.7, true, ConstantFlux).unwrap();
        assert_eq!(
            (pipe.nusselt, pipe.friction, pipe.exact),
            (Some(4.364), 0.064, true)
        );
        let plates = settled_duct(1000.0, 0.7, false, ConstantTemperature).unwrap();
        assert_eq!((plates.nusselt, plates.friction), (Some(7.541), 0.096));
        for re in [2300.0, 2999.0, 0.0, -5.0, f64::NAN] {
            assert_eq!(settled_duct(re, 0.7, true, ConstantFlux), None, "{re}");
        }
        // By hand: f = (0.79 ln 5e4 - 1.64)^-2, Nu = (f/8) 49000 Pr / (1 + 12.7 (f/8)^1/2 (Pr^2/3 - 1)).
        let air = settled_duct(5.0e4, 0.7, true, ConstantFlux).unwrap();
        assert!((air.nusselt.unwrap() / 104.19 - 1.0).abs() < 1.0e-3);
        assert!((air.friction / 0.020957 - 1.0).abs() < 1.0e-4);
        let metal = settled_duct(5.0e4, 0.01, true, ConstantFlux).unwrap();
        assert_eq!(metal.nusselt, None);
    }

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol * b.abs().max(1.0),
            "{a} vs {b} (relative tolerance {tol})"
        );
    }

    #[test]
    fn flat_plate_laminar_and_mixed() {
        let c = flat_plate(1.0e5, 0.7, 0.026, 1.0).unwrap();
        close(c.nu, 0.664 * 1.0e5f64.sqrt() * 0.7f64.cbrt(), 1e-12);
        close(c.nu, 186.4, 1e-3);
        close(c.h, c.nu * 0.026, 1e-12);
        // Mixed boundary layer at Re 1e6, Pr 0.71: (0.037 Re^0.8 - 871) Pr^(1/3) = 1 305.6.
        let m = flat_plate(1.0e6, 0.71, 0.026, 1.0).unwrap();
        close(m.nu, 1_305.6, 1e-3);
        // Continuous across the transition within the usual few per cent.
        let lo = flat_plate(4.99e5, 0.71, 0.026, 1.0).unwrap().nu;
        let hi = flat_plate(5.01e5, 0.71, 0.026, 1.0).unwrap().nu;
        assert!((hi / lo - 1.0).abs() < 0.2, "{lo} {hi}");
        assert!(flat_plate(1.0e5, 1.0e4, 0.026, 1.0).is_err());
        assert!(flat_plate(-1.0, 0.7, 0.026, 1.0).is_err());
    }

    #[test]
    fn local_nusselt_is_twice_the_average_in_the_laminar_layer() {
        let l = flat_plate_local(1.0e5, 0.7, 0.026, 1.0).unwrap().nu;
        let a = flat_plate(1.0e5, 0.7, 0.026, 1.0).unwrap().nu;
        close(a / l, 2.0, 1e-12);
    }

    #[test]
    fn cylinder_and_sphere_correlations_match_hand_calculations() {
        // Churchill–Bernstein, Re 1e4, Pr 0.7: about 52.
        let c = cylinder_cross_flow(1.0e4, 0.7, 0.026, 0.05).unwrap();
        close(c.nu, 52.0, 0.03);
        assert!(cylinder_cross_flow(0.1, 1.0, 0.026, 0.05).is_err());
        // Whitaker, Re 1e4, Pr 0.7: 2 + (40 + 0.06*464.2) 0.7^0.4 = 2 + 67.8*0.867 = 60.8.
        let s = sphere(1.0e4, 0.7, 1.0, 0.026, 0.1).unwrap();
        close(s.nu, 60.8, 5e-3);
        assert!(sphere(1.0, 0.7, 1.0, 0.026, 0.1).is_err());
    }

    #[test]
    fn internal_flow_correlations_agree_where_they_overlap() {
        let db = dittus_boelter(5.0e4, 0.7, Direction::Heating, 0.026, 0.05).unwrap();
        close(db.nu, 0.023 * 5.0e4f64.powf(0.8) * 0.7f64.powf(0.4), 1e-12);
        close(db.nu, 114.8, 3e-3);
        let g = gnielinski(5.0e4, 0.7, 0.026, 0.05).unwrap();
        // The two agree within 10 % in their common range.
        assert!((g.nu / db.nu - 1.0).abs() < 0.1, "{} {}", g.nu, db.nu);
        // Cooling has the smaller Prandtl exponent (0.3 against 0.4), hence a higher Nu for Pr < 1.
        let cool = dittus_boelter(5.0e4, 0.7, Direction::Cooling, 0.026, 0.05).unwrap();
        assert!(cool.nu > db.nu);
        assert!(dittus_boelter(5.0e3, 0.7, Direction::Heating, 0.026, 0.05).is_err());
        assert!(gnielinski(1.0e7, 0.7, 0.026, 0.05).is_err());
        // Petukhov at Re = 1e5: f = 0.0180.
        close(petukhov_friction(1.0e5), 0.0180, 5e-3);
    }

    #[test]
    fn laminar_pipe_flow_has_the_fully_developed_values_and_an_entry_effect() {
        let t = laminar_pipe(1000.0, 7.0, WallCondition::ConstantFlux, 1.0, 0.6, 0.02).unwrap();
        close(t.nu, 4.36, 1e-12);
        let long = laminar_pipe(
            500.0,
            7.0,
            WallCondition::ConstantTemperature,
            1.0e4,
            0.6,
            0.02,
        )
        .unwrap();
        close(long.nu, 3.66, 5e-3);
        let short = laminar_pipe(
            500.0,
            7.0,
            WallCondition::ConstantTemperature,
            0.5,
            0.6,
            0.02,
        )
        .unwrap();
        assert!(short.nu > long.nu * 2.0);
        assert!(laminar_pipe(5000.0, 7.0, WallCondition::ConstantFlux, 1.0, 0.6, 0.02).is_err());
    }

    #[test]
    fn natural_convection_correlations() {
        // Air at 300 K: beta 1/300, nu 1.57e-5, alpha 2.2e-5; 0.3 m plate, ΔT 30 K.
        let ra = rayleigh(1.0 / 300.0, 30.0, 0.3, 1.57e-5, 2.2e-5).unwrap();
        close(
            ra,
            9.80665 / 300.0 * 30.0 * 0.027 / (1.57e-5 * 2.2e-5),
            1e-12,
        );
        let v = vertical_plate(1.0e9, 0.71, 0.026, 0.3).unwrap();
        // Ra = 1e9: Nu ≈ 120 (laminar-turbulent range of Churchill–Chu).
        close(v.nu, 120.0, 0.05);
        let h = horizontal_cylinder(1.0e6, 0.71, 0.026, 0.05).unwrap();
        // (0.60 + 0.387*10 / (1 + (0.559/0.71)^(9/16))^(8/27))^2 = 14.54
        close(h.nu, 14.54, 2e-3);
        let free = horizontal_plate(1.0e6, PlateFacing::Free, 0.71, 0.026, 0.1).unwrap();
        close(free.nu, 0.54 * 1.0e6f64.powf(0.25), 1e-12);
        let trapped = horizontal_plate(1.0e6, PlateFacing::Trapped, 0.71, 0.026, 0.1).unwrap();
        assert!(trapped.nu < free.nu);
        assert!(horizontal_plate(10.0, PlateFacing::Free, 0.71, 0.026, 0.1).is_err());
    }

    fn pin() -> Fin {
        // Incropera example 3.9-like pin fin: aluminium (k 240), D = 5 mm, h = 100, L = 50 mm.
        let d = 0.005;
        Fin {
            k: 240.0,
            h: 100.0,
            area: PI * d * d / 4.0,
            perimeter: PI * d,
            length: 0.05,
        }
    }

    #[test]
    fn a_pin_fin_loses_the_textbook_amount_of_heat() {
        let f = pin();
        let m = f.m().unwrap();
        close(m, (4.0_f64 * 100.0 / (240.0 * 0.005)).sqrt(), 1e-12);
        let a = f.analyse(100.0, Tip::Adiabatic).unwrap();
        let root = (f.h * f.perimeter * f.k * f.area).sqrt();
        close(a.heat, root * 100.0 * (m * 0.05).tanh(), 1e-12);
        // An infinite fin is the upper bound; a short one with an adiabatic tip is close to it.
        let inf = f.analyse(100.0, Tip::Infinite).unwrap();
        assert!(inf.heat > a.heat);
        // A convective tip loses more than an adiabatic one, less than a tip held at the base.
        let c = f.analyse(100.0, Tip::Convective(100.0)).unwrap();
        assert!(c.heat > a.heat);
        close(a.efficiency, fin_efficiency(m * 0.05).unwrap(), 1e-12);
        assert!(a.effectiveness > 10.0);
        // A convective tip with h -> 0 is the adiabatic fin.
        let z = f.analyse(100.0, Tip::Convective(1e-12)).unwrap();
        close(z.heat, a.heat, 1e-9);
        // Prescribed tip temperature equal to the adiabatic tip value gives the same heat.
        let p = f
            .analyse(100.0, Tip::Prescribed(100.0 * a.tip_ratio))
            .unwrap();
        close(p.heat, a.heat, 1e-9);
        close(f.temperature_excess(100.0, 0.0).unwrap(), 100.0, 1e-12);
        close(
            f.temperature_excess(100.0, 0.05).unwrap(),
            100.0 * a.tip_ratio,
            1e-12,
        );
        assert!(f.temperature_excess(100.0, 0.1).is_err());
    }

    #[test]
    fn a_very_long_fin_tends_to_the_infinite_fin() {
        let mut f = pin();
        f.length = 2.0;
        let a = f.analyse(50.0, Tip::Adiabatic).unwrap();
        let inf = f.analyse(50.0, Tip::Infinite).unwrap();
        close(a.heat, inf.heat, 1e-9);
    }

    #[test]
    fn resistances_combine_in_series_and_parallel() {
        close(wall_resistance(0.1, 1.0, 2.0).unwrap(), 0.05, 1e-12);
        close(
            cylinder_resistance(0.01, 0.02, 50.0, 1.0).unwrap(),
            2.0f64.ln() / (2.0 * PI * 50.0),
            1e-12,
        );
        close(
            sphere_resistance(0.1, 0.2, 10.0).unwrap(),
            5.0 / (4.0 * PI * 10.0),
            1e-12,
        );
        close(convection_resistance(10.0, 2.0).unwrap(), 0.05, 1e-12);
        close(series(&[1.0, 2.0, 3.0]).unwrap(), 6.0, 1e-12);
        close(parallel(&[2.0, 2.0]).unwrap(), 1.0, 1e-12);
        close(
            critical_insulation_radius(0.05, 10.0).unwrap(),
            0.005,
            1e-12,
        );
        assert!(parallel(&[]).is_err());
        assert!(parallel(&[0.0]).is_err());
        assert!(cylinder_resistance(0.02, 0.01, 50.0, 1.0).is_err());
    }

    #[test]
    fn lumped_cooling_follows_the_exponential() {
        // A 10 mm copper sphere (rho 8933, c 385, k 401) in 25 C air, h 25.
        let r: f64 = 0.005;
        let v = 4.0 / 3.0 * PI * r.powi(3);
        let a = 4.0 * PI * r * r;
        let l = lumped(8933.0, 385.0, v, a, 25.0, 401.0, 100.0, 25.0, 0.0).unwrap();
        close(l.temperature, 100.0, 1e-12);
        assert!(l.biot < 0.1);
        close(l.tau, 8933.0 * 385.0 * (r / 3.0) / 25.0, 1e-9);
        let later = lumped(8933.0, 385.0, v, a, 25.0, 401.0, 100.0, 25.0, l.tau).unwrap();
        close(later.temperature, 25.0 + 75.0 / std::f64::consts::E, 1e-9);
    }

    #[test]
    fn the_semi_infinite_solid_has_the_error_function_profile() {
        let alpha: f64 = 1.1e-6;
        let t = 60.0;
        let depth = 2.0 * (alpha * t).sqrt();
        // erf(1) = 0.8427.
        close(
            semi_infinite_surface_temperature(alpha, depth, t, 20.0, 100.0).unwrap(),
            100.0 - 80.0 * 0.842_700_79,
            1e-6,
        );
        close(
            semi_infinite_surface_temperature(alpha, 0.0, t, 20.0, 100.0).unwrap(),
            100.0,
            1e-12,
        );
        let flux = semi_infinite_flux(1.0, alpha, t, 20.0, 100.0).unwrap();
        close(flux, 80.0 / (PI * alpha * t).sqrt(), 1e-12);
    }

    #[test]
    fn the_first_roots_match_incropera_table_5_1() {
        let w = one_term(Shape::PlaneWall, 1.0, 1.0, 0.0).unwrap();
        close(w.zeta1, 0.8603, 2e-4);
        close(w.c1, 1.1191, 2e-4);
        let s = one_term(Shape::Sphere, 1.0, 1.0, 0.0).unwrap();
        close(s.zeta1, PI / 2.0, 1e-9);
        close(s.c1, 4.0 / PI, 1e-9);
        // Large Biot number: surface temperature quickly follows the fluid.
        let big = one_term(Shape::PlaneWall, 100.0, 0.5, 1.0).unwrap();
        // The surface node is cos(zeta1) = 1.6 % of the centre excess at Bi = 100.
        assert!(big.at / big.centre < 0.02, "{} {}", big.at, big.centre);
        assert!(one_term(Shape::PlaneWall, 1.0, 0.05, 0.0).is_err());
        // The centre cools slower than a point nearer the surface.
        let inner = one_term(Shape::Sphere, 2.0, 0.6, 0.5).unwrap();
        assert!(inner.at < inner.centre);
    }

    #[test]
    fn radiation_relations() {
        close(blackbody_emissive_power(300.0).unwrap(), 459.3, 1e-3);
        close(wien_peak_wavelength(5800.0).unwrap(), 4.996e-7, 1e-3);
        close(
            radiation_to_surroundings(0.9, 400.0, 300.0).unwrap(),
            0.9 * SIGMA * (400.0f64.powi(4) - 300.0f64.powi(4)),
            1e-12,
        );
        // Infinite parallel plates, both 0.8: q'' = σ ΔT⁴ / (1/ε1 + 1/ε2 - 1).
        let q = enclosure_exchange(0.8, 1.0, 400.0, 0.8, 1.0, 300.0, 1.0).unwrap();
        close(
            q,
            SIGMA * (400.0f64.powi(4) - 300.0f64.powi(4)) / (1.25 + 1.25 - 1.0),
            1e-12,
        );
        let h = radiation_coefficient(0.9, 400.0, 300.0).unwrap();
        close(
            h * 100.0,
            radiation_to_surroundings(0.9, 400.0, 300.0).unwrap(),
            1e-12,
        );
        assert!(enclosure_exchange(0.0, 1.0, 400.0, 0.8, 1.0, 300.0, 1.0).is_err());
    }

    #[test]
    fn view_factors_of_discs_and_rectangles() {
        // Incropera: coaxial discs, r1 = r2 = L: F = 0.382.
        close(
            view_factor_coaxial_discs(1.0, 1.0, 1.0).unwrap(),
            0.382,
            2e-3,
        );
        // Aligned parallel squares of side L, distance L: F = 0.1998.
        close(
            view_factor_parallel_rectangles(1.0, 1.0, 1.0).unwrap(),
            0.1998,
            2e-3,
        );
        // Close together the facing view factor tends to 1.
        assert!(view_factor_parallel_rectangles(1.0, 1.0, 0.01).unwrap() > 0.97);
    }

    #[test]
    fn effectiveness_relations_match_the_textbook_limits() {
        close(
            effectiveness(Arrangement::Counter, 1.0, 1.0).unwrap(),
            0.5,
            1e-12,
        );
        close(
            effectiveness(Arrangement::Parallel, 1.0, 1.0).unwrap(),
            (1.0 - (-2.0f64).exp()) / 2.0,
            1e-12,
        );
        // Cr = 0: every arrangement reduces to 1 - exp(-NTU).
        for arr in [
            Arrangement::Parallel,
            Arrangement::Counter,
            Arrangement::ShellAndTube,
            Arrangement::CrossUnmixed,
        ] {
            close(
                effectiveness(arr, 2.0, 0.0).unwrap(),
                1.0 - (-2.0f64).exp(),
                1e-9,
            );
        }
        // Counterflow beats cross-flow (both unmixed) beats one-shell-pass beats parallel flow.
        let e = |a| effectiveness(a, 2.0, 0.5).unwrap();
        assert!(e(Arrangement::Counter) > e(Arrangement::CrossUnmixed));
        assert!(e(Arrangement::CrossUnmixed) > e(Arrangement::ShellAndTube));
        assert!(e(Arrangement::ShellAndTube) > e(Arrangement::Parallel));
        // Effectiveness grows with NTU and is bounded by 1.
        assert!(effectiveness(Arrangement::Counter, 50.0, 0.5).unwrap() < 1.0);
        assert!(effectiveness(Arrangement::Counter, 1.0, 1.5).is_err());
    }

    #[test]
    fn rating_an_exchanger_balances_the_heat_and_sizing_inverts_it() {
        let x = rate_exchanger(Arrangement::Counter, 2000.0, 4000.0, 3000.0, 400.0, 300.0).unwrap();
        close(x.cr, 0.5, 1e-12);
        close(x.ntu, 1.5, 1e-12);
        close(x.q, 2000.0 * (400.0 - x.t_hot_out), 1e-12);
        close(x.q, 4000.0 * (x.t_cold_out - 300.0), 1e-12);
        // The same duty from the log-mean temperature difference.
        let l = lmtd(400.0 - x.t_cold_out, x.t_hot_out - 300.0).unwrap();
        close(3000.0 * l, x.q, 1e-9);
        let ua =
            ua_for_effectiveness(Arrangement::Counter, 2000.0, 4000.0, x.effectiveness).unwrap();
        close(ua, 3000.0, 1e-6);
        assert!(ua_for_effectiveness(Arrangement::Parallel, 2000.0, 2000.0, 0.9).is_err());
        assert!(rate_exchanger(Arrangement::Counter, 1.0, 1.0, 1.0, 300.0, 400.0).is_err());
        close(lmtd(50.0, 50.0).unwrap(), 50.0, 1e-12);
    }
}
