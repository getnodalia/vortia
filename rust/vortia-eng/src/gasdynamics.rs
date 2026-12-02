// SPDX-License-Identifier: GPL-3.0-or-later
//! Compressible flow of a perfect gas: isentropic relations, normal and oblique shocks,
//! conical shocks (Taylor–Maccoll), Prandtl–Meyer expansion, Fanno and Rayleigh flow and the
//! quasi-one-dimensional converging–diverging nozzle.
//!
//! The relations are those of NACA Report 1135 ("Equations, tables and charts for
//! compressible flow") and of Anderson's *Modern Compressible Flow*; the tests compare with the
//! tabulated values. Angles are in radians unless a name says degrees.

use crate::solve::brent;
use crate::{Result, domain, finite, gamma_ok, no_solution, non_negative, positive};

/// Ratio of specific heats of air.
pub const GAMMA_AIR: f64 = 1.4;

// ----------------------------------------------------------------------------------------
// Isentropic flow
// ----------------------------------------------------------------------------------------

/// The isentropic ratios at one Mach number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Isentropic {
    /// Mach number.
    pub mach: f64,
    /// Total to static temperature, `T0/T`.
    pub t0_t: f64,
    /// Total to static pressure, `p0/p`.
    pub p0_p: f64,
    /// Total to static density, `ρ0/ρ`.
    pub rho0_rho: f64,
    /// Area to sonic-throat area, `A/A*`.
    pub a_astar: f64,
}

/// Isentropic ratios at Mach number `m` (`m >= 0`).
pub fn isentropic(m: f64, gamma: f64) -> Result<Isentropic> {
    gamma_ok(gamma)?;
    non_negative("Mach number", m)?;
    let t0_t = 1.0 + 0.5 * (gamma - 1.0) * m * m;
    Ok(Isentropic {
        mach: m,
        t0_t,
        p0_p: t0_t.powf(gamma / (gamma - 1.0)),
        rho0_rho: t0_t.powf(1.0 / (gamma - 1.0)),
        a_astar: area_ratio(m, gamma),
    })
}

/// `A/A*` for Mach `m` (infinite at 0).
fn area_ratio(m: f64, gamma: f64) -> f64 {
    let t = (2.0 / (gamma + 1.0)) * (1.0 + 0.5 * (gamma - 1.0) * m * m);
    t.powf((gamma + 1.0) / (2.0 * (gamma - 1.0))) / m
}

/// The Mach number whose total to static pressure ratio is `p0_p` (`>= 1`).
pub fn mach_from_pressure_ratio(p0_p: f64, gamma: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    finite("pressure ratio", p0_p)?;
    if p0_p < 1.0 {
        return domain(format!("p0/p cannot be below 1, got {p0_p}"));
    }
    Ok((2.0 / (gamma - 1.0) * (p0_p.powf((gamma - 1.0) / gamma) - 1.0)).sqrt())
}

/// The Mach number whose total to static temperature ratio is `t0_t` (`>= 1`).
pub fn mach_from_temperature_ratio(t0_t: f64, gamma: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    finite("temperature ratio", t0_t)?;
    if t0_t < 1.0 {
        return domain(format!("T0/T cannot be below 1, got {t0_t}"));
    }
    Ok((2.0 / (gamma - 1.0) * (t0_t - 1.0)).sqrt())
}

/// Which side of the sonic throat a duct Mach number lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Branch {
    /// `M < 1`.
    Subsonic,
    /// `M > 1`.
    Supersonic,
}

/// The Mach number at area ratio `A/A*` (`>= 1`) on the given branch.
pub fn mach_from_area_ratio(a_astar: f64, gamma: f64, branch: Branch) -> Result<f64> {
    gamma_ok(gamma)?;
    finite("area ratio", a_astar)?;
    if a_astar < 1.0 {
        return domain(format!("A/A* cannot be below 1, got {a_astar}"));
    }
    if (a_astar - 1.0).abs() < 1e-14 {
        return Ok(1.0);
    }
    let f = |m: f64| area_ratio(m, gamma) - a_astar;
    match branch {
        Branch::Subsonic => brent(f, 1e-9, 1.0, 1e-14),
        Branch::Supersonic => brent(f, 1.0, 1e4, 1e-14),
    }
}

/// Mass flow through a choked throat of area `a` (m²) fed from total conditions `p0` (Pa),
/// `t0` (K), for a gas with constant `r` (J/(kg K)), kg/s.
pub fn choked_mass_flow(p0: f64, t0: f64, a: f64, gamma: f64, r: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    positive("total pressure", p0)?;
    positive("total temperature", t0)?;
    positive("area", a)?;
    positive("gas constant", r)?;
    Ok(p0 * a / t0.sqrt()
        * (gamma / r).sqrt()
        * (2.0 / (gamma + 1.0)).powf((gamma + 1.0) / (2.0 * (gamma - 1.0))))
}

// ----------------------------------------------------------------------------------------
// Normal shock
// ----------------------------------------------------------------------------------------

/// The jump across a normal shock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalShock {
    /// Upstream Mach number.
    pub m1: f64,
    /// Downstream Mach number.
    pub m2: f64,
    /// Static pressure ratio `p2/p1`.
    pub p2_p1: f64,
    /// Density ratio `ρ2/ρ1`.
    pub rho2_rho1: f64,
    /// Static temperature ratio `T2/T1`.
    pub t2_t1: f64,
    /// Total pressure ratio `p02/p01`.
    pub p02_p01: f64,
}

/// A normal shock in front of Mach number `m1 >= 1`.
pub fn normal_shock(m1: f64, gamma: f64) -> Result<NormalShock> {
    gamma_ok(gamma)?;
    finite("Mach number", m1)?;
    if m1 < 1.0 {
        return domain(format!("a shock needs a supersonic flow, got Mach {m1}"));
    }
    let g = gamma;
    let m1sq = m1 * m1;
    let p2_p1 = 1.0 + 2.0 * g / (g + 1.0) * (m1sq - 1.0);
    let rho2_rho1 = (g + 1.0) * m1sq / ((g - 1.0) * m1sq + 2.0);
    let t2_t1 = p2_p1 / rho2_rho1;
    let m2 = (((g - 1.0) * m1sq + 2.0) / (2.0 * g * m1sq - (g - 1.0))).sqrt();
    let p02_p01 = rho2_rho1.powf(g / (g - 1.0)) * (1.0 / p2_p1).powf(1.0 / (g - 1.0));
    Ok(NormalShock {
        m1,
        m2,
        p2_p1,
        rho2_rho1,
        t2_t1,
        p02_p01,
    })
}

/// The upstream Mach number of a normal shock whose pressure ratio is `p2_p1` (`>= 1`).
pub fn normal_shock_from_pressure_ratio(p2_p1: f64, gamma: f64) -> Result<NormalShock> {
    gamma_ok(gamma)?;
    finite("pressure ratio", p2_p1)?;
    if p2_p1 < 1.0 {
        return domain(format!(
            "a shock raises the pressure: p2/p1 >= 1, got {p2_p1}"
        ));
    }
    let m1 = (1.0 + (gamma + 1.0) / (2.0 * gamma) * (p2_p1 - 1.0)).sqrt();
    normal_shock(m1, gamma)
}

// ----------------------------------------------------------------------------------------
// Oblique shock
// ----------------------------------------------------------------------------------------

/// Which of the two shock angles a deflection allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    /// The smaller angle: what a wedge in a free stream makes.
    Weak,
    /// The larger angle: what a high back pressure makes.
    Strong,
}

/// The state behind an oblique shock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObliqueShock {
    /// Upstream Mach number.
    pub m1: f64,
    /// Flow deflection angle θ, rad.
    pub theta: f64,
    /// Shock wave angle β, rad.
    pub beta: f64,
    /// Downstream Mach number.
    pub m2: f64,
    /// Static pressure ratio.
    pub p2_p1: f64,
    /// Density ratio.
    pub rho2_rho1: f64,
    /// Static temperature ratio.
    pub t2_t1: f64,
    /// Total pressure ratio.
    pub p02_p01: f64,
}

/// The deflection θ a shock of wave angle `beta` makes in Mach `m1` (the θ–β–M relation).
fn theta_of_beta(m1: f64, beta: f64, gamma: f64) -> f64 {
    let m1sq = m1 * m1;
    let s = beta.sin();
    let num = 2.0 * (m1sq * s * s - 1.0) / beta.tan();
    let den = m1sq * (gamma + (2.0 * beta).cos()) + 2.0;
    (num / den).atan()
}

/// The largest deflection a straight shock can turn Mach `m1` by, and the wave angle at which
/// it happens: `(θ_max, β_at_max)`.
pub fn max_deflection(m1: f64, gamma: f64) -> Result<(f64, f64)> {
    gamma_ok(gamma)?;
    finite("Mach number", m1)?;
    if m1 <= 1.0 {
        return domain(format!("an oblique shock needs Mach above 1, got {m1}"));
    }
    let m2 = m1 * m1;
    let sin2 = ((gamma + 1.0) / 4.0 * m2 - 1.0
        + ((gamma + 1.0) * (1.0 + 0.5 * (gamma - 1.0) * m2 + (gamma + 1.0) / 16.0 * m2 * m2))
            .sqrt())
        / (gamma * m2);
    let beta = sin2.clamp(0.0, 1.0).sqrt().asin();
    Ok((theta_of_beta(m1, beta, gamma), beta))
}

/// The oblique shock that turns Mach `m1` by `theta` (rad), on the weak or strong branch.
pub fn oblique_shock(m1: f64, theta: f64, gamma: f64, strength: Strength) -> Result<ObliqueShock> {
    gamma_ok(gamma)?;
    finite("Mach number", m1)?;
    finite("deflection", theta)?;
    if m1 <= 1.0 {
        return domain(format!("an oblique shock needs Mach above 1, got {m1}"));
    }
    if theta < 0.0 {
        return domain("the deflection is measured into the flow: it cannot be negative");
    }
    let mu = (1.0 / m1).asin();
    let (theta_max, beta_max) = max_deflection(m1, gamma)?;
    if theta > theta_max {
        return no_solution(format!(
            "no attached shock: Mach {m1:.3} can be turned at most {:.3}°, asked {:.3}°",
            theta_max.to_degrees(),
            theta.to_degrees()
        ));
    }
    let beta = if theta == 0.0 {
        match strength {
            Strength::Weak => mu,
            Strength::Strong => std::f64::consts::FRAC_PI_2,
        }
    } else {
        let f = |b: f64| theta_of_beta(m1, b, gamma) - theta;
        match strength {
            Strength::Weak => brent(f, mu, beta_max, 1e-14)?,
            Strength::Strong => brent(f, beta_max, std::f64::consts::FRAC_PI_2, 1e-14)?,
        }
    };
    let mn1 = m1 * beta.sin();
    let n = normal_shock(mn1.max(1.0), gamma)?;
    let sin_arg = (beta - theta).sin();
    let m2 = if sin_arg.abs() < 1e-12 {
        n.m2
    } else {
        n.m2 / sin_arg
    };
    Ok(ObliqueShock {
        m1,
        theta,
        beta,
        m2,
        p2_p1: n.p2_p1,
        rho2_rho1: n.rho2_rho1,
        t2_t1: n.t2_t1,
        p02_p01: n.p02_p01,
    })
}

/// The wave angle β of the shock wave of a given downstream pressure ratio (`>= 1`), weak branch.
pub fn oblique_shock_from_pressure_ratio(m1: f64, p2_p1: f64, gamma: f64) -> Result<ObliqueShock> {
    gamma_ok(gamma)?;
    finite("Mach number", m1)?;
    finite("pressure ratio", p2_p1)?;
    if m1 <= 1.0 {
        return domain(format!("an oblique shock needs Mach above 1, got {m1}"));
    }
    let mn1 = (1.0 + (gamma + 1.0) / (2.0 * gamma) * (p2_p1 - 1.0)).sqrt();
    if mn1 > m1 || p2_p1 < 1.0 {
        return no_solution(format!(
            "p2/p1 = {p2_p1} is outside 1 to {:.4}, the normal-shock ratio of Mach {m1}",
            normal_shock(m1, gamma)?.p2_p1
        ));
    }
    let beta = (mn1 / m1).asin();
    let theta = theta_of_beta(m1, beta, gamma);
    oblique_shock(m1, theta.max(0.0), gamma, Strength::Weak)
}

// ----------------------------------------------------------------------------------------
// Conical shock (Taylor–Maccoll)
// ----------------------------------------------------------------------------------------

/// The flow over a cone in a supersonic stream: the attached conical shock and the surface state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConeFlow {
    /// Free-stream Mach number.
    pub m1: f64,
    /// Cone half-angle, rad.
    pub cone: f64,
    /// Shock wave angle, rad.
    pub beta: f64,
    /// Mach number on the cone surface.
    pub m_surface: f64,
    /// Surface pressure over free-stream pressure.
    pub p_surface_p1: f64,
    /// Surface temperature over free-stream temperature.
    pub t_surface_t1: f64,
}

/// Integrates the Taylor–Maccoll equation from the shock at angle `beta` down to the ray where
/// the velocity is tangent to the cone: returns `(cone half-angle, non-dimensional speed there)`.
fn taylor_maccoll(m1: f64, beta: f64, gamma: f64) -> Result<(f64, f64)> {
    let delta = theta_of_beta(m1, beta, gamma);
    let shock = normal_shock((m1 * beta.sin()).max(1.0), gamma)?;
    let sin_arg = (beta - delta).sin();
    let m2 = if sin_arg.abs() < 1e-12 {
        1.0
    } else {
        shock.m2 / sin_arg
    };
    let g1 = 0.5 * (gamma - 1.0);
    // Speed over the limiting speed sqrt(2 h0).
    let v = (g1 * m2 * m2 / (1.0 + g1 * m2 * m2)).sqrt();
    let (mut vr, mut vt) = (v * (beta - delta).cos(), -v * (beta - delta).sin());
    let mut th = beta;
    let rhs = |th: f64, vr: f64, vt: f64| -> (f64, f64) {
        let a2 = g1 * (1.0 - vr * vr - vt * vt);
        let dvt = (vt * vt * vr - a2 * (2.0 * vr + vt / th.tan())) / (a2 - vt * vt);
        (vt, dvt)
    };
    let h = -2.0e-4;
    for _ in 0..20_000 {
        let (k1r, k1t) = rhs(th, vr, vt);
        let (k2r, k2t) = rhs(th + 0.5 * h, vr + 0.5 * h * k1r, vt + 0.5 * h * k1t);
        let (k3r, k3t) = rhs(th + 0.5 * h, vr + 0.5 * h * k2r, vt + 0.5 * h * k2t);
        let (k4r, k4t) = rhs(th + h, vr + h * k3r, vt + h * k3t);
        let nvr = vr + h / 6.0 * (k1r + 2.0 * k2r + 2.0 * k3r + k4r);
        let nvt = vt + h / 6.0 * (k1t + 2.0 * k2t + 2.0 * k3t + k4t);
        if !nvr.is_finite() || !nvt.is_finite() {
            return no_solution("the Taylor–Maccoll integration left the physical range");
        }
        if nvt >= 0.0 {
            // Linear interpolation to Vθ = 0.
            let f = vt / (vt - nvt);
            let th0 = th + f * h;
            let vr0 = vr + f * (nvr - vr);
            return Ok((th0, vr0.abs()));
        }
        th += h;
        vr = nvr;
        vt = nvt;
        if th <= 1e-4 {
            break;
        }
    }
    no_solution("the flow behind the shock does not reach a cone surface")
}

/// The flow over a cone of half-angle `cone` (rad) in Mach `m1`, weak-shock solution.
pub fn cone_flow(m1: f64, cone: f64, gamma: f64) -> Result<ConeFlow> {
    gamma_ok(gamma)?;
    finite("Mach number", m1)?;
    finite("cone angle", cone)?;
    if m1 <= 1.0 {
        return domain(format!("a conical shock needs Mach above 1, got {m1}"));
    }
    if cone <= 0.0 || cone >= std::f64::consts::FRAC_PI_2 {
        return domain("the cone half-angle must be between 0° and 90°");
    }
    let mu = (1.0 / m1).asin();
    let (_, beta_max) = max_deflection(m1, gamma)?;
    // Cone angle grows with β from 0 at the Mach angle: bracket in the weak branch.
    let lo = mu + 1e-9;
    let hi = beta_max;
    let top = taylor_maccoll(m1, hi, gamma).map(|r| r.0)?;
    if cone > top {
        return no_solution(format!(
            "no attached conical shock: Mach {m1:.3} carries a cone of at most {:.2}°",
            top.to_degrees()
        ));
    }
    let beta = brent(
        |b| taylor_maccoll(m1, b, gamma).map_or(f64::NAN, |r| r.0) - cone,
        lo,
        hi,
        1e-12,
    )?;
    let (_, v) = taylor_maccoll(m1, beta, gamma)?;
    let g1 = 0.5 * (gamma - 1.0);
    let m_surface = (v * v / (g1 * (1.0 - v * v))).sqrt();
    let n = normal_shock((m1 * beta.sin()).max(1.0), gamma)?;
    let up = isentropic(m1, gamma)?;
    let sf = isentropic(m_surface, gamma)?;
    // Total pressure after the shock is p01 p02/p01; the surface is isentropic from there.
    let p_surf_p1 = up.p0_p * n.p02_p01 / sf.p0_p;
    let t_surf_t1 = up.t0_t / sf.t0_t;
    Ok(ConeFlow {
        m1,
        cone,
        beta,
        m_surface,
        p_surface_p1: p_surf_p1,
        t_surface_t1: t_surf_t1,
    })
}

// ----------------------------------------------------------------------------------------
// Prandtl–Meyer expansion
// ----------------------------------------------------------------------------------------

/// The Prandtl–Meyer function `ν(M)`, rad (`M >= 1`).
pub fn prandtl_meyer(m: f64, gamma: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    finite("Mach number", m)?;
    if m < 1.0 {
        return domain(format!(
            "the Prandtl–Meyer function needs Mach >= 1, got {m}"
        ));
    }
    let k = ((gamma + 1.0) / (gamma - 1.0)).sqrt();
    let s = (m * m - 1.0).sqrt();
    Ok(k * (s / k).atan() - s.atan())
}

/// The largest angle a flow can turn by expanding into a vacuum, rad.
pub fn max_prandtl_meyer(gamma: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    Ok(0.5 * std::f64::consts::PI * (((gamma + 1.0) / (gamma - 1.0)).sqrt() - 1.0))
}

/// The Mach number whose Prandtl–Meyer angle is `nu` rad.
pub fn mach_from_prandtl_meyer(nu: f64, gamma: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    finite("angle", nu)?;
    if nu < 0.0 {
        return domain("the Prandtl–Meyer angle cannot be negative");
    }
    let nu_max = max_prandtl_meyer(gamma)?;
    if nu >= nu_max {
        return no_solution(format!(
            "an expansion of {:.2}° is beyond the {:.2}° that reaches a vacuum",
            nu.to_degrees(),
            nu_max.to_degrees()
        ));
    }
    if nu == 0.0 {
        return Ok(1.0);
    }
    brent(
        |m| prandtl_meyer(m, gamma).unwrap_or(f64::NAN) - nu,
        1.0,
        1e6,
        1e-13,
    )
}

/// The flow after a Prandtl–Meyer expansion fan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Expansion {
    /// Upstream Mach number.
    pub m1: f64,
    /// Turning angle, rad.
    pub theta: f64,
    /// Downstream Mach number.
    pub m2: f64,
    /// Static pressure ratio `p2/p1` (below 1).
    pub p2_p1: f64,
    /// Static temperature ratio.
    pub t2_t1: f64,
    /// Density ratio.
    pub rho2_rho1: f64,
    /// Mach angle of the leading wave, rad.
    pub mu1: f64,
    /// Mach angle of the trailing wave, rad.
    pub mu2: f64,
}

/// A supersonic flow of Mach `m1` turning an expansion corner of `theta` rad.
pub fn expansion(m1: f64, theta: f64, gamma: f64) -> Result<Expansion> {
    gamma_ok(gamma)?;
    non_negative("turning angle", theta)?;
    let nu1 = prandtl_meyer(m1, gamma)?;
    let m2 = mach_from_prandtl_meyer(nu1 + theta, gamma)?;
    let a = isentropic(m1, gamma)?;
    let b = isentropic(m2, gamma)?;
    Ok(Expansion {
        m1,
        theta,
        m2,
        p2_p1: a.p0_p / b.p0_p,
        t2_t1: a.t0_t / b.t0_t,
        rho2_rho1: a.rho0_rho / b.rho0_rho,
        mu1: (1.0 / m1).asin(),
        mu2: (1.0 / m2).asin(),
    })
}

// ----------------------------------------------------------------------------------------
// Fanno flow (adiabatic duct with friction)
// ----------------------------------------------------------------------------------------

/// Fanno-flow ratios to the sonic state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fanno {
    /// Mach number.
    pub mach: f64,
    /// `4 f L*/D` with the Fanning friction factor `f` (a Darcy factor `λ` gives `λ L*/D`).
    pub fl_star_d: f64,
    /// `p/p*`.
    pub p_pstar: f64,
    /// `T/T*`.
    pub t_tstar: f64,
    /// `ρ/ρ*`.
    pub rho_rhostar: f64,
    /// `V/V*`.
    pub v_vstar: f64,
    /// `p0/p0*`.
    pub p0_p0star: f64,
}

/// `4fL*/D` at Mach `m`.
fn fanno_l(m: f64, g: f64) -> f64 {
    let m2 = m * m;
    (1.0 - m2) / (g * m2) + (g + 1.0) / (2.0 * g) * ((g + 1.0) * m2 / (2.0 + (g - 1.0) * m2)).ln()
}

/// Fanno-flow ratios at Mach `m > 0`.
pub fn fanno(m: f64, gamma: f64) -> Result<Fanno> {
    gamma_ok(gamma)?;
    positive("Mach number", m)?;
    let g = gamma;
    let m2 = m * m;
    let q = 2.0 + (g - 1.0) * m2;
    let rho_rhostar = (q / ((g + 1.0) * m2)).sqrt();
    Ok(Fanno {
        mach: m,
        fl_star_d: fanno_l(m, g),
        p_pstar: ((g + 1.0) / q).sqrt() / m,
        t_tstar: (g + 1.0) / q,
        rho_rhostar,
        v_vstar: 1.0 / rho_rhostar,
        p0_p0star: (q / (g + 1.0)).powf((g + 1.0) / (2.0 * (g - 1.0))) / m,
    })
}

/// The largest `4fL*/D` a supersonic flow can carry (the Mach-infinity limit).
pub fn fanno_max_supersonic(gamma: f64) -> Result<f64> {
    gamma_ok(gamma)?;
    let g = gamma;
    Ok((g + 1.0) / (2.0 * g) * ((g + 1.0) / (g - 1.0)).ln() - 1.0 / g)
}

/// The Mach number at `4fL*/D = fl` on the given branch.
pub fn fanno_mach_from_length(fl: f64, gamma: f64, branch: Branch) -> Result<f64> {
    gamma_ok(gamma)?;
    non_negative("4fL*/D", fl)?;
    if fl == 0.0 {
        return Ok(1.0);
    }
    match branch {
        Branch::Subsonic => brent(|m| fanno_l(m, gamma) - fl, 1e-8, 1.0, 1e-14),
        Branch::Supersonic => {
            let max = fanno_max_supersonic(gamma)?;
            if fl >= max {
                return no_solution(format!(
                    "a supersonic flow cannot carry 4fL*/D above {max:.5}, got {fl}"
                ));
            }
            brent(|m| fanno_l(m, gamma) - fl, 1.0, 1e8, 1e-14)
        }
    }
}

/// The end of a friction duct of `4fL/D = fl` entered at Mach `m1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FannoDuct {
    /// Exit Mach number (1 when the duct chokes at its end).
    pub m2: f64,
    /// Whether the flow is choked: the duct is at least as long as `L*`.
    pub choked: bool,
    /// The length that would bring the inlet flow to Mach 1, as `4fL*/D`.
    pub fl_star_d: f64,
    /// Exit to inlet static pressure.
    pub p2_p1: f64,
    /// Exit to inlet static temperature.
    pub t2_t1: f64,
    /// Exit to inlet total pressure.
    pub p02_p01: f64,
}

/// The exit of an adiabatic constant-area duct with friction, `fl = 4fL/D`, entered at `m1`.
pub fn fanno_duct(m1: f64, fl: f64, gamma: f64) -> Result<FannoDuct> {
    positive("Mach number", m1)?;
    non_negative("4fL/D", fl)?;
    let a = fanno(m1, gamma)?;
    let branch = if m1 < 1.0 {
        Branch::Subsonic
    } else {
        Branch::Supersonic
    };
    let remaining = a.fl_star_d - fl;
    let (m2, choked) = if remaining <= 0.0 {
        (1.0, true)
    } else {
        (fanno_mach_from_length(remaining, gamma, branch)?, false)
    };
    let b = fanno(m2, gamma)?;
    Ok(FannoDuct {
        m2,
        choked,
        fl_star_d: a.fl_star_d,
        p2_p1: b.p_pstar / a.p_pstar,
        t2_t1: b.t_tstar / a.t_tstar,
        p02_p01: b.p0_p0star / a.p0_p0star,
    })
}

// ----------------------------------------------------------------------------------------
// Rayleigh flow (frictionless duct with heat addition)
// ----------------------------------------------------------------------------------------

/// Rayleigh-flow ratios to the sonic state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rayleigh {
    /// Mach number.
    pub mach: f64,
    /// `T0/T0*`.
    pub t0_t0star: f64,
    /// `p/p*`.
    pub p_pstar: f64,
    /// `T/T*`.
    pub t_tstar: f64,
    /// `ρ/ρ*`.
    pub rho_rhostar: f64,
    /// `p0/p0*`.
    pub p0_p0star: f64,
}

fn rayleigh_t0(m: f64, g: f64) -> f64 {
    let m2 = m * m;
    (g + 1.0) * m2 * (2.0 + (g - 1.0) * m2) / (1.0 + g * m2).powi(2)
}

/// Rayleigh-flow ratios at Mach `m >= 0`.
pub fn rayleigh(m: f64, gamma: f64) -> Result<Rayleigh> {
    gamma_ok(gamma)?;
    non_negative("Mach number", m)?;
    let g = gamma;
    let m2 = m * m;
    let denom = 1.0 + g * m2;
    Ok(Rayleigh {
        mach: m,
        t0_t0star: rayleigh_t0(m, g),
        p_pstar: (g + 1.0) / denom,
        t_tstar: ((g + 1.0) * m / denom).powi(2),
        rho_rhostar: if m == 0.0 {
            f64::INFINITY
        } else {
            denom / ((g + 1.0) * m2)
        },
        p0_p0star: (g + 1.0) / denom * ((2.0 + (g - 1.0) * m2) / (g + 1.0)).powf(g / (g - 1.0)),
    })
}

/// The Mach number with `T0/T0* = ratio` (in `(0, 1]`) on the given branch.
pub fn rayleigh_mach_from_t0(ratio: f64, gamma: f64, branch: Branch) -> Result<f64> {
    gamma_ok(gamma)?;
    finite("T0/T0*", ratio)?;
    let g = gamma;
    if ratio <= 0.0 || ratio > 1.0 + 1e-12 {
        return domain(format!("T0/T0* is between 0 and 1, got {ratio}"));
    }
    if ratio >= 1.0 {
        return Ok(1.0);
    }
    match branch {
        Branch::Subsonic => brent(|m| rayleigh_t0(m, g) - ratio, 0.0, 1.0, 1e-14),
        Branch::Supersonic => {
            let floor = (g * g - 1.0) / (g * g);
            let floor = floor.max(0.0);
            if ratio <= floor {
                return no_solution(format!(
                    "T0/T0* = {ratio} is below the supersonic limit {floor:.5}"
                ));
            }
            brent(|m| rayleigh_t0(m, g) - ratio, 1.0, 1e8, 1e-14)
        }
    }
}

/// The exit of a frictionless constant-area duct that adds heat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayleighDuct {
    /// Exit Mach number.
    pub m2: f64,
    /// Total temperature ratio `T02/T01` the heat makes.
    pub t02_t01: f64,
    /// The `T02/T01` at which the exit chokes: heat beyond this changes the inlet.
    pub t02_t01_choked: f64,
    /// Exit to inlet static pressure.
    pub p2_p1: f64,
    /// Exit to inlet static temperature.
    pub t2_t1: f64,
    /// Exit to inlet total pressure.
    pub p02_p01: f64,
}

/// The exit Mach number of a frictionless duct entered at `m1` whose total temperature rises by
/// the factor `t02_t01` (heat addition `> 1`, removal `< 1`).
pub fn rayleigh_duct(m1: f64, t02_t01: f64, gamma: f64) -> Result<RayleighDuct> {
    positive("Mach number", m1)?;
    positive("total temperature ratio", t02_t01)?;
    let a = rayleigh(m1, gamma)?;
    let choked_ratio = 1.0 / a.t0_t0star;
    let target = a.t0_t0star * t02_t01;
    if target > 1.0 + 1e-12 {
        return no_solution(format!(
            "the flow chokes: T02/T01 cannot exceed {choked_ratio:.5} for Mach {m1}"
        ));
    }
    let branch = if m1 < 1.0 {
        Branch::Subsonic
    } else {
        Branch::Supersonic
    };
    let m2 = rayleigh_mach_from_t0(target.min(1.0), gamma, branch)?;
    let b = rayleigh(m2, gamma)?;
    Ok(RayleighDuct {
        m2,
        t02_t01,
        t02_t01_choked: choked_ratio,
        p2_p1: b.p_pstar / a.p_pstar,
        t2_t1: b.t_tstar / a.t_tstar,
        p02_p01: b.p0_p0star / a.p0_p0star,
    })
}

// ----------------------------------------------------------------------------------------
// Converging–diverging nozzle
// ----------------------------------------------------------------------------------------

/// How a converging–diverging nozzle flows at a given back pressure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NozzleRegime {
    /// No pressure difference: no flow.
    NoFlow,
    /// Subsonic everywhere, the throat not choked.
    Subsonic,
    /// Choked, with a normal shock in the diverging part (at area ratio `shock_a_astar`).
    ShockInside {
        /// Mach number just upstream of the shock.
        m_before: f64,
        /// `A/A*` where the shock stands.
        shock_a_astar: f64,
    },
    /// The shock has reached the exit plane (second critical pressure).
    ShockAtExit,
    /// Choked and supersonic to the exit; the exit pressure is below ambient and the flow
    /// recompresses outside through oblique shocks.
    OverExpanded,
    /// Exit pressure equals ambient (third critical pressure).
    Design,
    /// Exit pressure above ambient: the jet expands outside through fans.
    UnderExpanded,
}

/// A converging–diverging nozzle fed from a reservoir.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nozzle {
    /// Reservoir total pressure, Pa.
    pub p0: f64,
    /// Reservoir total temperature, K.
    pub t0: f64,
    /// Throat area, m².
    pub a_throat: f64,
    /// Exit area, m².
    pub a_exit: f64,
    /// Ratio of specific heats.
    pub gamma: f64,
    /// Gas constant, J/(kg K).
    pub r: f64,
}

/// The flow through a nozzle at one back pressure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NozzleFlow {
    /// How the nozzle flows.
    pub regime: NozzleRegime,
    /// Mass flow, kg/s.
    pub mass_flow: f64,
    /// Mach number at the exit plane.
    pub m_exit: f64,
    /// Static pressure at the exit plane, Pa.
    pub p_exit: f64,
    /// Static temperature at the exit plane, K.
    pub t_exit: f64,
    /// Exit velocity, m/s.
    pub v_exit: f64,
    /// Thrust `ṁ V_e + (p_e − p_b) A_e`, N.
    pub thrust: f64,
    /// Thrust coefficient `F/(p0 A_t)`.
    pub thrust_coefficient: f64,
    /// Back pressure that makes the first critical state (subsonic exit, throat just sonic), Pa.
    pub p_back_first_critical: f64,
    /// Back pressure that puts the shock at the exit plane, Pa.
    pub p_back_second_critical: f64,
    /// Back pressure of the design (shock-free, perfectly expanded) flow, Pa.
    pub p_back_design: f64,
    /// Whether an over-expanded exit is likely to separate inside (Summerfield: `p_e < 0.4 p_b`).
    pub separation_likely: bool,
}

impl Nozzle {
    /// Fails unless every field is positive and the exit is at least as large as the throat.
    fn check(&self) -> Result<()> {
        gamma_ok(self.gamma)?;
        positive("reservoir pressure", self.p0)?;
        positive("reservoir temperature", self.t0)?;
        positive("throat area", self.a_throat)?;
        positive("exit area", self.a_exit)?;
        positive("gas constant", self.r)?;
        if self.a_exit < self.a_throat {
            return domain("the exit area must be at least the throat area");
        }
        Ok(())
    }

    /// Specific impulse-like exit state for given exit Mach.
    fn exit_state(&self, m_exit: f64) -> (f64, f64) {
        let t_exit = self.t0 / (1.0 + 0.5 * (self.gamma - 1.0) * m_exit * m_exit);
        (t_exit, m_exit * (self.gamma * self.r * t_exit).sqrt())
    }

    /// The flow at ambient (back) pressure `p_back` (Pa).
    pub fn flow(&self, p_back: f64) -> Result<NozzleFlow> {
        self.check()?;
        positive("back pressure", p_back)?;
        let g = self.gamma;
        let ratio = self.a_exit / self.a_throat;
        let me_sub = mach_from_area_ratio(ratio, g, Branch::Subsonic)?;
        let me_sup = mach_from_area_ratio(ratio, g, Branch::Supersonic)?;
        let p1 = self.p0 / isentropic(me_sub, g)?.p0_p;
        let p3 = self.p0 / isentropic(me_sup, g)?.p0_p;
        let p2 = p3 * normal_shock(me_sup, g)?.p2_p1;
        let mdot_choked = choked_mass_flow(self.p0, self.t0, self.a_throat, g, self.r)?;
        let make = |regime, mdot: f64, m_exit: f64, p_exit: f64| -> NozzleFlow {
            let (t_exit, v_exit) = self.exit_state(m_exit);
            let thrust = mdot * v_exit + (p_exit - p_back) * self.a_exit;
            NozzleFlow {
                regime,
                mass_flow: mdot,
                m_exit,
                p_exit,
                t_exit,
                v_exit,
                thrust,
                thrust_coefficient: thrust / (self.p0 * self.a_throat),
                p_back_first_critical: p1,
                p_back_second_critical: p2,
                p_back_design: p3,
                separation_likely: matches!(regime, NozzleRegime::OverExpanded)
                    && p_exit < 0.4 * p_back,
            }
        };
        if p_back >= self.p0 {
            return Ok(make(NozzleRegime::NoFlow, 0.0, 0.0, self.p0));
        }
        if p_back > p1 {
            // Not choked: the exit pressure is the back pressure.
            let me = mach_from_pressure_ratio(self.p0 / p_back, g)?;
            let a_star = self.a_exit / area_ratio(me, g);
            let mdot = choked_mass_flow(self.p0, self.t0, a_star, g, self.r)?;
            return Ok(make(NozzleRegime::Subsonic, mdot, me, p_back));
        }
        if p_back > p2 {
            // Shock inside the diverging part: find the Mach number in front of it.
            let exit_pressure = |ms: f64| -> Result<f64> {
                let sh = normal_shock(ms, g)?;
                let a_s = area_ratio(ms, g) * self.a_throat;
                let a_star2 = a_s / area_ratio(sh.m2, g);
                let me = mach_from_area_ratio(self.a_exit / a_star2, g, Branch::Subsonic)?;
                Ok(self.p0 * sh.p02_p01 / isentropic(me, g)?.p0_p)
            };
            let ms = brent(
                |ms| exit_pressure(ms).unwrap_or(f64::NAN) - p_back,
                1.0,
                me_sup,
                1e-13,
            )?;
            let sh = normal_shock(ms, g)?;
            let a_star2 = area_ratio(ms, g) * self.a_throat / area_ratio(sh.m2, g);
            let me = mach_from_area_ratio(self.a_exit / a_star2, g, Branch::Subsonic)?;
            return Ok(make(
                NozzleRegime::ShockInside {
                    m_before: ms,
                    shock_a_astar: area_ratio(ms, g),
                },
                mdot_choked,
                me,
                p_back,
            ));
        }
        let regime = if (p_back - p2).abs() <= 1e-9 * p2 {
            NozzleRegime::ShockAtExit
        } else if (p_back - p3).abs() <= 1e-9 * p3 {
            NozzleRegime::Design
        } else if p_back > p3 {
            NozzleRegime::OverExpanded
        } else {
            NozzleRegime::UnderExpanded
        };
        Ok(make(regime, mdot_choked, me_sup, p3))
    }

    /// The exit-to-throat area ratio that expands to ambient pressure `p_ambient` exactly.
    pub fn design_area_ratio(&self, p_ambient: f64) -> Result<f64> {
        gamma_ok(self.gamma)?;
        positive("reservoir pressure", self.p0)?;
        positive("ambient pressure", p_ambient)?;
        if p_ambient >= self.p0 {
            return domain("the ambient pressure must be below the reservoir pressure");
        }
        let m = mach_from_pressure_ratio(self.p0 / p_ambient, self.gamma)?;
        Ok(area_ratio(m, self.gamma))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: f64 = 1.4;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} vs {b} (tolerance {tol})");
    }

    #[test]
    fn isentropic_ratios_match_the_naca_1135_table() {
        let a = isentropic(2.0, G).unwrap();
        close(a.p0_p, 7.8244, 1e-4);
        close(a.t0_t, 1.8, 1e-12);
        close(a.rho0_rho, 4.3469, 1e-4);
        close(a.a_astar, 1.6875, 1e-4);
        let b = isentropic(0.5, G).unwrap();
        close(b.p0_p, 1.1862, 1e-4);
        close(b.a_astar, 1.3398, 1e-4);
        close(isentropic(1.0, G).unwrap().a_astar, 1.0, 1e-14);
    }

    #[test]
    fn the_area_ratio_inverts_on_both_branches() {
        close(
            mach_from_area_ratio(1.6875, G, Branch::Supersonic).unwrap(),
            2.0,
            1e-9,
        );
        close(
            mach_from_area_ratio(1.3398, G, Branch::Subsonic).unwrap(),
            0.5,
            1e-4,
        );
        close(
            mach_from_area_ratio(2.0, G, Branch::Supersonic).unwrap(),
            2.197,
            1e-3,
        );
        close(
            mach_from_area_ratio(2.0, G, Branch::Subsonic).unwrap(),
            0.3059,
            1e-4,
        );
        assert!(mach_from_area_ratio(0.9, G, Branch::Supersonic).is_err());
    }

    #[test]
    fn a_choked_throat_passes_0_0404_p0_a_over_root_t0_in_air() {
        let m = choked_mass_flow(1.0e6, 300.0, 1e-3, G, 287.0).unwrap();
        // p0 A / sqrt(T0) * sqrt(g/R) * (2/(g+1))^3 = 57.735 * 0.069843 * 0.578704
        close(m, 2.3336, 1e-3);
    }

    #[test]
    fn normal_shock_matches_the_tables() {
        let s = normal_shock(2.0, G).unwrap();
        close(s.m2, 0.57735, 1e-5);
        close(s.p2_p1, 4.5, 1e-12);
        close(s.rho2_rho1, 2.6667, 1e-4);
        close(s.t2_t1, 1.6875, 1e-4);
        close(s.p02_p01, 0.72087, 1e-5);
        let s3 = normal_shock(3.0, G).unwrap();
        close(s3.m2, 0.47519, 1e-5);
        close(s3.p2_p1, 10.333, 1e-3);
        close(s3.p02_p01, 0.32834, 1e-5);
        assert!(normal_shock(0.9, G).is_err());
        close(normal_shock(1.0, G).unwrap().p2_p1, 1.0, 1e-14);
    }

    #[test]
    fn the_shock_pressure_ratio_gives_back_the_mach_number() {
        close(
            normal_shock_from_pressure_ratio(4.5, G).unwrap().m1,
            2.0,
            1e-12,
        );
    }

    #[test]
    fn oblique_shock_matches_the_theta_beta_m_charts() {
        // Mach 2, 10 degrees: weak shock at 39.31 degrees, downstream Mach 1.64, p2/p1 1.707.
        let s = oblique_shock(2.0, 10f64.to_radians(), G, Strength::Weak).unwrap();
        close(s.beta.to_degrees(), 39.31, 0.01);
        close(s.m2, 1.641, 0.002);
        close(s.p2_p1, 1.707, 0.002);
        // Mach 3, 20 degrees (Anderson, example 4.1): 37.76 degrees, Mach 1.99, p2/p1 3.77.
        let s = oblique_shock(3.0, 20f64.to_radians(), G, Strength::Weak).unwrap();
        close(s.beta.to_degrees(), 37.76, 0.01);
        close(s.m2, 1.994, 0.003);
        close(s.p2_p1, 3.771, 0.005);
        // Strong branch of the same: 83.7 degrees, subsonic behind.
        let t = oblique_shock(3.0, 20f64.to_radians(), G, Strength::Strong).unwrap();
        assert!(t.beta.to_degrees() > 80.0 && t.m2 < 1.0);
    }

    #[test]
    fn the_largest_deflection_is_found_and_a_larger_one_has_no_attached_shock() {
        let (theta, beta) = max_deflection(2.0, G).unwrap();
        close(theta.to_degrees(), 22.97, 0.01);
        close(beta.to_degrees(), 64.67, 0.02);
        assert!(oblique_shock(2.0, 25f64.to_radians(), G, Strength::Weak).is_err());
        // At the maximum both branches meet.
        let w = oblique_shock(2.0, theta, G, Strength::Weak).unwrap();
        let s = oblique_shock(2.0, theta, G, Strength::Strong).unwrap();
        close(w.beta, s.beta, 1e-6);
    }

    #[test]
    fn a_zero_deflection_is_a_mach_wave() {
        let s = oblique_shock(2.0, 0.0, G, Strength::Weak).unwrap();
        close(s.beta, (0.5f64).asin(), 1e-12);
        close(s.p2_p1, 1.0, 1e-12);
        close(s.m2, 2.0, 1e-9);
    }

    #[test]
    fn a_shock_of_a_given_pressure_ratio_is_found_on_the_weak_branch() {
        let s = oblique_shock_from_pressure_ratio(3.0, 3.771, G).unwrap();
        close(s.theta.to_degrees(), 20.0, 0.02);
    }

    #[test]
    fn a_cone_shock_is_weaker_than_a_wedge_shock_of_the_same_angle() {
        let wedge = oblique_shock(2.0, 10f64.to_radians(), G, Strength::Weak).unwrap();
        let cone = cone_flow(2.0, 10f64.to_radians(), G).unwrap();
        // NACA 1135 / Taylor–Maccoll tables: about 31.3 degrees for a 10 degree cone at Mach 2.
        close(cone.beta.to_degrees(), 31.3, 0.3);
        assert!(cone.beta < wedge.beta);
        assert!(
            cone.m_surface > wedge.m2,
            "cone surface is faster than behind a wedge"
        );
        assert!(cone.p_surface_p1 > 1.0 && cone.p_surface_p1 < wedge.p2_p1);
        // Hypersonic: Mach 5, 15 degree cone, shock close to 20 degrees (a wedge makes 24.3).
        let h = cone_flow(5.0, 15f64.to_radians(), G).unwrap();
        close(h.beta.to_degrees(), 20.0, 0.3);
    }

    #[test]
    fn a_cone_too_blunt_for_the_mach_number_has_no_attached_shock() {
        assert!(cone_flow(1.5, 50f64.to_radians(), G).is_err());
        assert!(cone_flow(0.9, 10f64.to_radians(), G).is_err());
    }

    #[test]
    fn prandtl_meyer_matches_the_tables() {
        close(prandtl_meyer(2.0, G).unwrap().to_degrees(), 26.380, 1e-3);
        close(prandtl_meyer(3.0, G).unwrap().to_degrees(), 49.757, 1e-3);
        close(max_prandtl_meyer(G).unwrap().to_degrees(), 130.454, 1e-3);
        close(
            mach_from_prandtl_meyer(26.380f64.to_radians(), G).unwrap(),
            2.0,
            1e-4,
        );
        assert!(mach_from_prandtl_meyer(131f64.to_radians(), G).is_err());
    }

    #[test]
    fn an_expansion_fan_follows_the_isentropic_relations() {
        // Mach 2 turned 10 degrees: ν2 = 36.38 deg, M2 = 2.386, p drops to 0.5480 of upstream.
        let e = expansion(2.0, 10f64.to_radians(), G).unwrap();
        close(e.m2, 2.386, 2e-3);
        close(e.p2_p1, 0.5480, 2e-3);
        assert!(e.mu2 < e.mu1);
    }

    #[test]
    fn fanno_flow_matches_the_tables() {
        let a = fanno(2.0, G).unwrap();
        close(a.fl_star_d, 0.30500, 1e-5);
        close(a.p_pstar, 0.40825, 1e-5);
        close(a.t_tstar, 0.66667, 1e-5);
        close(a.rho_rhostar, 0.61237, 1e-5);
        close(a.p0_p0star, 1.6875, 1e-4);
        let b = fanno(0.5, G).unwrap();
        close(b.fl_star_d, 1.0691, 1e-4);
        close(b.p_pstar, 2.1381, 1e-4);
        close(b.p0_p0star, 1.3398, 1e-4);
        close(fanno(1.0, G).unwrap().fl_star_d, 0.0, 1e-14);
        close(fanno_max_supersonic(G).unwrap(), 0.82153, 1e-4);
    }

    #[test]
    fn a_friction_duct_chokes_when_it_is_longer_than_l_star() {
        // Mach 0.5 inlet: L* has 4fL*/D = 1.0691. A duct of 0.5 reaches Mach 0.6 or so.
        let d = fanno_duct(0.5, 0.5, G).unwrap();
        assert!(!d.choked && d.m2 > 0.5 && d.m2 < 1.0);
        close(fanno(d.m2, G).unwrap().fl_star_d, 1.0691 - 0.5, 1e-4);
        assert!(d.p02_p01 < 1.0 && d.p2_p1 < 1.0);
        assert!(fanno_duct(0.5, 2.0, G).unwrap().choked);
        // Supersonic: friction slows the flow towards Mach 1.
        let s = fanno_duct(2.0, 0.2, G).unwrap();
        assert!(s.m2 < 2.0 && s.m2 > 1.0);
        assert!(fanno_mach_from_length(1.0, G, Branch::Supersonic).is_err());
    }

    #[test]
    fn rayleigh_flow_matches_the_tables() {
        let a = rayleigh(2.0, G).unwrap();
        close(a.t0_t0star, 0.79339, 1e-5);
        close(a.p_pstar, 0.36364, 1e-5);
        close(a.t_tstar, 0.52893, 1e-5);
        close(a.p0_p0star, 1.5031, 1e-4);
        let b = rayleigh(0.5, G).unwrap();
        close(b.t0_t0star, 0.69136, 1e-5);
        close(b.p_pstar, 1.7778, 1e-4);
        close(b.t_tstar, 0.79012, 1e-5);
        close(b.p0_p0star, 1.1141, 1e-4);
    }

    #[test]
    fn heat_added_to_a_subsonic_flow_speeds_it_up_until_it_chokes() {
        // Mach 0.5, double the total temperature: T0/T0* = 0.69136 * 2 > 1, so it chokes first.
        assert!(rayleigh_duct(0.5, 2.0, G).is_err());
        let d = rayleigh_duct(0.5, 1.4, G).unwrap();
        assert!(d.m2 > 0.5 && d.m2 < 1.0);
        close(d.t02_t01_choked, 1.0 / 0.69136, 1e-4);
        assert!(d.p02_p01 < 1.0, "heat addition loses total pressure");
        // Cooling slows a subsonic flow.
        assert!(rayleigh_duct(0.5, 0.8, G).unwrap().m2 < 0.5);
        close(
            rayleigh_mach_from_t0(0.79339, G, Branch::Supersonic).unwrap(),
            2.0,
            1e-4,
        );
    }

    fn nozzle() -> Nozzle {
        Nozzle {
            p0: 1.0e6,
            t0: 3000.0,
            a_throat: 0.01,
            a_exit: 0.02,
            gamma: G,
            r: 287.0,
        }
    }

    #[test]
    fn the_critical_pressures_of_an_area_ratio_two_nozzle() {
        let f = nozzle().flow(0.5e6).unwrap();
        // A/A* = 2: exit Mach 0.3059 (first) and 2.197 (design); p/p0 = 0.9372 and 0.0939.
        close(f.p_back_first_critical / 1.0e6, 0.9372, 5e-4);
        close(f.p_back_design / 1.0e6, 0.0939, 2e-4);
        // The shock at the exit: p2/p1 of Mach 2.197 is 5.4656.
        close(f.p_back_second_critical / f.p_back_design, 5.4656, 0.01);
    }

    #[test]
    fn each_back_pressure_regime_is_recognised_and_mass_flow_is_conserved() {
        let n = nozzle();
        let choked = choked_mass_flow(n.p0, n.t0, n.a_throat, G, n.r).unwrap();
        let above = n.flow(0.99e6).unwrap();
        assert_eq!(above.regime, NozzleRegime::Subsonic);
        assert!(above.mass_flow < choked && above.m_exit < 0.4);
        assert_eq!(n.flow(1.0e6).unwrap().regime, NozzleRegime::NoFlow);
        let f = n.flow(0.7e6).unwrap();
        assert!(
            matches!(f.regime, NozzleRegime::ShockInside { .. }),
            "{:?}",
            f.regime
        );
        close(f.mass_flow, choked, 1e-12);
        close(f.p_exit, 0.7e6, 1e-3);
        assert!(f.m_exit < 1.0);
        let over = n.flow(0.3e6).unwrap();
        assert_eq!(over.regime, NozzleRegime::OverExpanded);
        close(over.m_exit, 2.197, 1e-3);
        assert!(over.p_exit < 0.3e6);
        let under = n.flow(0.05e6).unwrap();
        assert_eq!(under.regime, NozzleRegime::UnderExpanded);
        assert!(
            under.thrust > over.thrust,
            "thrust grows as ambient pressure falls"
        );
    }

    #[test]
    fn a_shock_inside_the_nozzle_stands_between_the_throat_and_the_exit() {
        let n = nozzle();
        let f = n.flow(0.6e6).unwrap();
        let NozzleRegime::ShockInside {
            m_before,
            shock_a_astar,
        } = f.regime
        else {
            panic!("{:?}", f.regime);
        };
        assert!(m_before > 1.0 && shock_a_astar > 1.0 && shock_a_astar < 2.0);
        // Raising the back pressure moves the shock towards the throat.
        let g = n.flow(0.8e6).unwrap();
        let NozzleRegime::ShockInside { m_before: m2, .. } = g.regime else {
            panic!("{:?}", g.regime);
        };
        assert!(m2 < m_before);
    }

    #[test]
    fn the_design_flow_has_the_ideal_thrust_coefficient() {
        let n = nozzle();
        let pa = n.flow(0.3e6).unwrap().p_back_design;
        let f = n.flow(pa).unwrap();
        assert_eq!(f.regime, NozzleRegime::Design);
        // C_F = sqrt(2 g^2/(g-1) (2/(g+1))^((g+1)/(g-1)) (1 - (pe/p0)^((g-1)/g))) at design.
        let g = G;
        let cf = (2.0 * g * g / (g - 1.0)
            * (2.0 / (g + 1.0)).powf((g + 1.0) / (g - 1.0))
            * (1.0 - (f.p_exit / n.p0).powf((g - 1.0) / g)))
        .sqrt();
        close(f.thrust_coefficient, cf, 1e-9);
    }

    #[test]
    fn the_design_area_ratio_expands_to_ambient_pressure() {
        let n = nozzle();
        let ratio = n.design_area_ratio(0.0939e6).unwrap();
        close(ratio, 2.0, 5e-3);
        assert!(n.design_area_ratio(2.0e6).is_err());
    }

    #[test]
    fn a_nozzle_with_a_bad_input_is_refused() {
        let mut n = nozzle();
        n.a_exit = 0.005;
        assert!(n.flow(1e5).is_err());
        n = nozzle();
        n.gamma = 0.9;
        assert!(n.flow(1e5).is_err());
        assert!(nozzle().flow(-1.0).is_err());
    }
}
