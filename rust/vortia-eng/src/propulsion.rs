// SPDX-License-Identifier: GPL-3.0-or-later
//! Rocket performance and orbital mechanics: the rocket equation and staging, the ideal
//! thrust chamber, circular and elliptic orbits, and Hohmann and plane-change manoeuvres.
//!
//! Two-body, point-mass relations; the figures are what a first design pass needs, not a
//! trajectory simulation.

use crate::{Result, domain, finite, gamma_ok, no_solution, positive};

/// Standard gravity used to define specific impulse, m/s².
pub const G0: f64 = 9.806_65;
/// Earth's gravitational parameter `μ = GM`, m³/s² (WGS 84).
pub const MU_EARTH: f64 = 3.986_004_418e14;
/// Earth's equatorial radius, m.
pub const R_EARTH: f64 = 6_378_137.0;

// ----------------------------------------------------------------------------------------
// Rocket equation and staging
// ----------------------------------------------------------------------------------------

/// The velocity change `Δv = Isp g0 ln(m0/mf)` (Tsiolkovsky), m/s.
pub fn delta_v(isp: f64, m0: f64, mf: f64) -> Result<f64> {
    positive("specific impulse", isp)?;
    positive("initial mass", m0)?;
    positive("final mass", mf)?;
    if mf > m0 {
        return domain("the final mass cannot exceed the initial mass");
    }
    Ok(isp * G0 * (m0 / mf).ln())
}

/// The mass ratio `m0/mf` a velocity change `dv` needs at specific impulse `isp`.
pub fn mass_ratio(isp: f64, dv: f64) -> Result<f64> {
    positive("specific impulse", isp)?;
    finite("velocity change", dv)?;
    Ok((dv.abs() / (isp * G0)).exp())
}

/// The propellant mass that gives `dv` to a vehicle of final (burn-out) mass `mf`, kg.
pub fn propellant_for(isp: f64, dv: f64, mf: f64) -> Result<f64> {
    positive("final mass", mf)?;
    Ok(mf * (mass_ratio(isp, dv)? - 1.0))
}

/// One stage of a launch vehicle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    /// Vacuum specific impulse, s.
    pub isp: f64,
    /// Structural (dry) mass, kg.
    pub dry_mass: f64,
    /// Propellant mass, kg.
    pub propellant_mass: f64,
}

/// What each stage and the vehicle as a whole can do.
#[derive(Debug, Clone, PartialEq)]
pub struct Staging {
    /// Velocity change of each stage, first stage first, m/s.
    pub stage_dv: Vec<f64>,
    /// Total velocity change, m/s.
    pub total_dv: f64,
    /// Mass at lift-off, kg.
    pub liftoff_mass: f64,
    /// Payload as a fraction of lift-off mass.
    pub payload_fraction: f64,
}

/// The performance of `stages` (first stage first) carrying `payload` kg.
pub fn staging(stages: &[Stage], payload: f64) -> Result<Staging> {
    positive("payload", payload)?;
    if stages.is_empty() {
        return domain("a vehicle needs at least one stage");
    }
    let mut above = payload;
    let mut masses = Vec::with_capacity(stages.len());
    for s in stages.iter().rev() {
        positive("specific impulse", s.isp)?;
        positive("dry mass", s.dry_mass)?;
        positive("propellant mass", s.propellant_mass)?;
        let start = above + s.dry_mass + s.propellant_mass;
        masses.push((s.isp, start, start - s.propellant_mass));
        above = start;
    }
    masses.reverse();
    let stage_dv: Vec<f64> = masses
        .iter()
        .map(|&(isp, m0, mf)| isp * G0 * (m0 / mf).ln())
        .collect();
    Ok(Staging {
        total_dv: stage_dv.iter().sum(),
        stage_dv,
        liftoff_mass: above,
        payload_fraction: payload / above,
    })
}

// ----------------------------------------------------------------------------------------
// The ideal thrust chamber
// ----------------------------------------------------------------------------------------

/// A thrust chamber of an ideal gas: the numbers that set its performance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chamber {
    /// Chamber (total) pressure, Pa.
    pub p_chamber: f64,
    /// Chamber (total) temperature, K.
    pub t_chamber: f64,
    /// Ratio of specific heats of the exhaust.
    pub gamma: f64,
    /// Gas constant of the exhaust `R*/M`, J/(kg K).
    pub r: f64,
    /// Throat area, m².
    pub a_throat: f64,
    /// Exit pressure the nozzle expands to, Pa.
    pub p_exit: f64,
    /// Ambient pressure, Pa (0 for vacuum).
    pub p_ambient: f64,
}

/// The performance of a [`Chamber`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Performance {
    /// Characteristic velocity `c* = p_c A_t / ṁ`, m/s.
    pub c_star: f64,
    /// Exhaust velocity at the exit, m/s.
    pub v_exit: f64,
    /// Mass flow, kg/s.
    pub mass_flow: f64,
    /// Exit-to-throat area ratio.
    pub expansion_ratio: f64,
    /// Thrust coefficient `F/(p_c A_t)`.
    pub thrust_coefficient: f64,
    /// Thrust, N.
    pub thrust: f64,
    /// Specific impulse `F/(ṁ g0)`, s.
    pub isp: f64,
}

/// Ideal (isentropic, one-dimensional, perfectly adapted flow to `p_exit`) performance.
pub fn chamber_performance(c: &Chamber) -> Result<Performance> {
    let g = gamma_ok(c.gamma)?;
    positive("chamber pressure", c.p_chamber)?;
    positive("chamber temperature", c.t_chamber)?;
    positive("gas constant", c.r)?;
    positive("throat area", c.a_throat)?;
    positive("exit pressure", c.p_exit)?;
    crate::non_negative("ambient pressure", c.p_ambient)?;
    if c.p_exit >= c.p_chamber {
        return domain("the exit pressure must be below the chamber pressure");
    }
    let gamma_fn = g.sqrt() * (2.0 / (g + 1.0)).powf((g + 1.0) / (2.0 * (g - 1.0)));
    let c_star = (c.r * c.t_chamber).sqrt() / gamma_fn;
    let pr = c.p_exit / c.p_chamber;
    let v_exit = (2.0 * g / (g - 1.0) * c.r * c.t_chamber * (1.0 - pr.powf((g - 1.0) / g))).sqrt();
    let mass_flow = c.p_chamber * c.a_throat / c_star;
    let m_exit = crate::gasdynamics::mach_from_pressure_ratio(1.0 / pr, g)?;
    let expansion_ratio = crate::gasdynamics::isentropic(m_exit, g)?.a_astar;
    let a_exit = expansion_ratio * c.a_throat;
    let thrust = mass_flow * v_exit + (c.p_exit - c.p_ambient) * a_exit;
    Ok(Performance {
        c_star,
        v_exit,
        mass_flow,
        expansion_ratio,
        thrust_coefficient: thrust / (c.p_chamber * c.a_throat),
        thrust,
        isp: thrust / (mass_flow * G0),
    })
}

// ----------------------------------------------------------------------------------------
// Orbits
// ----------------------------------------------------------------------------------------

/// Speed on a circular orbit of radius `r` around a body of parameter `mu`, m/s.
pub fn circular_velocity(mu: f64, r: f64) -> Result<f64> {
    positive("gravitational parameter", mu)?;
    positive("radius", r)?;
    Ok((mu / r).sqrt())
}

/// Escape speed at radius `r`, m/s.
pub fn escape_velocity(mu: f64, r: f64) -> Result<f64> {
    Ok(std::f64::consts::SQRT_2 * circular_velocity(mu, r)?)
}

/// Speed at radius `r` on an orbit of semi-major axis `a` (the vis-viva equation), m/s.
pub fn vis_viva(mu: f64, r: f64, a: f64) -> Result<f64> {
    positive("gravitational parameter", mu)?;
    positive("radius", r)?;
    finite("semi-major axis", a)?;
    let v2 = mu * (2.0 / r - 1.0 / a);
    if v2 < 0.0 {
        return domain(format!(
            "radius {r} m is outside the orbit of semi-major axis {a} m"
        ));
    }
    Ok(v2.sqrt())
}

/// An elliptic orbit about a body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// Semi-major axis, m.
    pub semi_major_axis: f64,
    /// Eccentricity.
    pub eccentricity: f64,
    /// Periapsis radius, m.
    pub r_periapsis: f64,
    /// Apoapsis radius, m.
    pub r_apoapsis: f64,
    /// Period, s.
    pub period: f64,
    /// Speed at periapsis, m/s.
    pub v_periapsis: f64,
    /// Speed at apoapsis, m/s.
    pub v_apoapsis: f64,
    /// Specific orbital energy `-μ/2a`, J/kg.
    pub energy: f64,
}

/// The orbit with periapsis radius `rp` and apoapsis radius `ra` (`ra >= rp`), m.
pub fn orbit(mu: f64, rp: f64, ra: f64) -> Result<Orbit> {
    positive("gravitational parameter", mu)?;
    positive("periapsis radius", rp)?;
    positive("apoapsis radius", ra)?;
    if ra < rp {
        return domain("the apoapsis radius cannot be below the periapsis radius");
    }
    let a = 0.5 * (rp + ra);
    Ok(Orbit {
        semi_major_axis: a,
        eccentricity: (ra - rp) / (ra + rp),
        r_periapsis: rp,
        r_apoapsis: ra,
        period: 2.0 * std::f64::consts::PI * (a.powi(3) / mu).sqrt(),
        v_periapsis: vis_viva(mu, rp, a)?,
        v_apoapsis: vis_viva(mu, ra, a)?,
        energy: -mu / (2.0 * a),
    })
}

/// A two-impulse Hohmann transfer between circular, coplanar orbits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hohmann {
    /// First burn (leaving the inner/outer orbit), m/s.
    pub dv1: f64,
    /// Second burn (circularising), m/s.
    pub dv2: f64,
    /// Total velocity change, m/s.
    pub dv_total: f64,
    /// Time of flight on the transfer ellipse (half its period), s.
    pub transfer_time: f64,
    /// Semi-major axis of the transfer ellipse, m.
    pub transfer_semi_major_axis: f64,
}

/// The Hohmann transfer from a circular orbit of radius `r1` to one of radius `r2`, m.
pub fn hohmann(mu: f64, r1: f64, r2: f64) -> Result<Hohmann> {
    positive("gravitational parameter", mu)?;
    positive("first radius", r1)?;
    positive("second radius", r2)?;
    let a = 0.5 * (r1 + r2);
    let v1 = circular_velocity(mu, r1)?;
    let v2 = circular_velocity(mu, r2)?;
    let dv1 = (vis_viva(mu, r1, a)? - v1).abs();
    let dv2 = (v2 - vis_viva(mu, r2, a)?).abs();
    Ok(Hohmann {
        dv1,
        dv2,
        dv_total: dv1 + dv2,
        transfer_time: std::f64::consts::PI * (a.powi(3) / mu).sqrt(),
        transfer_semi_major_axis: a,
    })
}

/// The velocity change of a pure plane change of `angle` rad at speed `v`, m/s.
pub fn plane_change(v: f64, angle: f64) -> Result<f64> {
    positive("speed", v)?;
    finite("angle", angle)?;
    Ok(2.0 * v * (0.5 * angle.abs()).sin())
}

/// The radius of a circular orbit whose period is `period` seconds, m (the synchronous
/// orbit for one sidereal day).
pub fn radius_for_period(mu: f64, period: f64) -> Result<f64> {
    positive("gravitational parameter", mu)?;
    positive("period", period)?;
    Ok((mu * (period / (2.0 * std::f64::consts::PI)).powi(2)).cbrt())
}

/// Burn-out speed needed to coast from radius `r` up to apoapsis radius `ra` (a ballistic
/// shot with no further burns), given the speed's direction is horizontal at `r`.
pub fn burnout_speed_for_apoapsis(mu: f64, r: f64, ra: f64) -> Result<f64> {
    if ra < r {
        return no_solution("the apoapsis must be above the burn-out radius");
    }
    let a = 0.5 * (r + ra);
    vis_viva(mu, r, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} vs {b} (tolerance {tol})");
    }

    #[test]
    fn the_rocket_equation_and_its_inverse() {
        let dv = delta_v(300.0, 1000.0, 100.0).unwrap();
        close(dv, 300.0 * G0 * 10f64.ln(), 1e-9);
        close(dv, 6774.2, 0.5);
        close(mass_ratio(300.0, dv).unwrap(), 10.0, 1e-9);
        close(propellant_for(300.0, dv, 100.0).unwrap(), 900.0, 1e-6);
        assert!(delta_v(300.0, 100.0, 1000.0).is_err());
    }

    #[test]
    fn two_stages_add_their_velocity_changes() {
        let s = staging(
            &[
                Stage {
                    isp: 280.0,
                    dry_mass: 4_000.0,
                    propellant_mass: 36_000.0,
                },
                Stage {
                    isp: 340.0,
                    dry_mass: 800.0,
                    propellant_mass: 7_200.0,
                },
            ],
            1_000.0,
        )
        .unwrap();
        close(s.liftoff_mass, 49_000.0, 1e-9);
        let first = 280.0 * G0 * (49_000.0f64 / 13_000.0).ln();
        let second = 340.0 * G0 * (9_000.0f64 / 1_800.0).ln();
        close(s.stage_dv[0], first, 1e-6);
        close(s.stage_dv[1], second, 1e-6);
        close(s.total_dv, first + second, 1e-6);
        close(s.payload_fraction, 1_000.0 / 49_000.0, 1e-12);
        assert!(staging(&[], 1.0).is_err());
    }

    #[test]
    fn the_ideal_chamber_matches_the_textbook_relations() {
        let c = Chamber {
            p_chamber: 7.0e6,
            t_chamber: 3_500.0,
            gamma: 1.2,
            r: 8_314.462 / 22.0,
            a_throat: 0.01,
            p_exit: 7.0e3,
            p_ambient: 0.0,
        };
        let p = chamber_performance(&c).unwrap();
        // c* = sqrt(R T0)/Γ with Γ = sqrt(g) (2/(g+1))^((g+1)/(2(g-1))) = 0.6485 for g = 1.2.
        close(p.c_star, (c.r * c.t_chamber).sqrt() / 0.648_52, 1.0);
        close(
            p.thrust,
            p.mass_flow * p.v_exit + c.p_exit * p.expansion_ratio * c.a_throat,
            1e-6,
        );
        close(p.isp, p.thrust / (p.mass_flow * G0), 1e-9);
        assert!(p.isp > 300.0 && p.isp < 500.0, "{}", p.isp);
        assert!(p.expansion_ratio > 20.0);
        // Ambient pressure at the exit pressure makes the specific impulse the plain v_e/g0.
        let adapted = chamber_performance(&Chamber {
            p_ambient: c.p_exit,
            ..c
        })
        .unwrap();
        close(adapted.isp, adapted.v_exit / G0, 1e-9);
        assert!(chamber_performance(&Chamber { p_exit: 8.0e6, ..c }).is_err());
    }

    #[test]
    fn circular_orbits_and_escape_in_low_earth_orbit() {
        let r = R_EARTH + 400_000.0;
        close(circular_velocity(MU_EARTH, r).unwrap(), 7_668.6, 0.2);
        close(escape_velocity(MU_EARTH, R_EARTH).unwrap(), 11_179.9, 0.5);
        let o = orbit(MU_EARTH, r, r).unwrap();
        close(o.period, 5_554.0, 3.0);
        close(o.eccentricity, 0.0, 1e-15);
        close(o.v_periapsis, circular_velocity(MU_EARTH, r).unwrap(), 1e-9);
    }

    #[test]
    fn a_molniya_orbit_has_a_twelve_hour_period_and_the_right_energy() {
        let o = orbit(MU_EARTH, R_EARTH + 500_000.0, R_EARTH + 39_900_000.0).unwrap();
        close(o.period / 3600.0, 12.0, 0.06);
        assert!(o.eccentricity > 0.7);
        close(o.energy, -MU_EARTH / (2.0 * o.semi_major_axis), 1e-6);
        assert!(o.v_periapsis > o.v_apoapsis);
    }

    #[test]
    fn leo_to_geo_by_hohmann_costs_about_3_9_kilometres_per_second() {
        let geo = radius_for_period(MU_EARTH, 86_164.1).unwrap();
        close(geo / 1e3, 42_164.0, 2.0);
        let h = hohmann(MU_EARTH, R_EARTH + 300_000.0, geo).unwrap();
        close(h.dv1, 2_425.0, 15.0);
        close(h.dv2, 1_467.0, 15.0);
        close(h.transfer_time / 3600.0, 5.27, 0.05);
        close(h.dv_total, h.dv1 + h.dv2, 1e-9);
        // Going down costs the same.
        let down = hohmann(MU_EARTH, geo, R_EARTH + 300_000.0).unwrap();
        close(down.dv_total, h.dv_total, 1e-6);
    }

    #[test]
    fn a_plane_change_is_cheapest_where_the_orbit_is_slowest() {
        let v = 7_700.0;
        close(
            plane_change(v, 28.5f64.to_radians()).unwrap(),
            2.0 * v * (14.25f64.to_radians()).sin(),
            1e-9,
        );
        close(
            plane_change(v, std::f64::consts::PI).unwrap(),
            2.0 * v,
            1e-9,
        );
    }

    #[test]
    fn vis_viva_refuses_a_radius_outside_the_orbit() {
        assert!(vis_viva(MU_EARTH, 5.0e7, 1.0e7).is_err());
        close(
            vis_viva(MU_EARTH, 1.0e7, 1.0e7).unwrap(),
            (MU_EARTH / 1.0e7).sqrt(),
            1e-9,
        );
        assert!(burnout_speed_for_apoapsis(MU_EARTH, 7.0e6, 6.0e6).is_err());
    }
}
