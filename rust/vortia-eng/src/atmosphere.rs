// SPDX-License-Identifier: GPL-3.0-or-later
//! The 1976 International Standard Atmosphere (ISO 2533, ICAO Doc 7488) from sea level to
//! 84 852 m geopotential (86 km geometric), with the speeds and Reynolds number a flight
//! condition needs.
//!
//! Temperature is piecewise linear in geopotential altitude; pressure follows from the
//! hydrostatic equation and the ideal gas law, layer by layer.

use crate::{Result, domain, finite, positive};

/// Standard gravity, m/s².
pub const G0: f64 = 9.806_65;
/// Specific gas constant of dry air, J/(kg K) (R* = 8.314 32 J/(mol K), M = 28.9644 g/mol).
pub const R_AIR: f64 = 287.052_87;
/// Ratio of specific heats of air.
pub const GAMMA_AIR: f64 = 1.4;
/// Sea-level standard pressure, Pa.
pub const P0: f64 = 101_325.0;
/// Sea-level standard temperature, K.
pub const T0: f64 = 288.15;
/// Sea-level standard density, kg/m³.
pub const RHO0: f64 = 1.225;
/// Radius used by the standard to convert geometric to geopotential altitude, m.
pub const EARTH_RADIUS: f64 = 6_356_766.0;
/// Highest geopotential altitude the model covers, m.
pub const H_MAX: f64 = 84_852.0;

/// Layer bases: geopotential altitude (m), base temperature (K) and lapse rate (K/m).
const LAYERS: [(f64, f64, f64); 7] = [
    (0.0, 288.15, -0.006_5),
    (11_000.0, 216.65, 0.0),
    (20_000.0, 216.65, 0.001),
    (32_000.0, 228.65, 0.002_8),
    (47_000.0, 270.65, 0.0),
    (51_000.0, 270.65, -0.002_8),
    (71_000.0, 214.65, -0.002),
];

/// The state of the air at one altitude.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Air {
    /// Geopotential altitude, m.
    pub altitude: f64,
    /// Static temperature, K.
    pub temperature: f64,
    /// Static pressure, Pa.
    pub pressure: f64,
    /// Density, kg/m³.
    pub density: f64,
    /// Speed of sound, m/s.
    pub speed_of_sound: f64,
    /// Dynamic viscosity (Sutherland), Pa s.
    pub viscosity: f64,
    /// Kinematic viscosity, m²/s.
    pub kinematic_viscosity: f64,
}

impl Air {
    /// Density ratio to sea level, `σ = ρ/ρ0`.
    #[must_use]
    pub fn sigma(&self) -> f64 {
        self.density / RHO0
    }

    /// Dynamic pressure `q = ½ρV²` at true airspeed `v`, Pa.
    #[must_use]
    pub fn dynamic_pressure(&self, v: f64) -> f64 {
        0.5 * self.density * v * v
    }

    /// Mach number at true airspeed `v`.
    #[must_use]
    pub fn mach(&self, v: f64) -> f64 {
        v / self.speed_of_sound
    }

    /// Reynolds number `ρ V L / μ` for a length `l`.
    #[must_use]
    pub fn reynolds(&self, v: f64, l: f64) -> f64 {
        self.density * v * l / self.viscosity
    }
}

/// Sutherland's law for the viscosity of air, Pa s (`β = 1.458e-6`, `S = 110.4 K`).
#[must_use]
pub fn sutherland_viscosity(temperature: f64) -> f64 {
    1.458e-6 * temperature.powf(1.5) / (temperature + 110.4)
}

/// Geopotential altitude of a geometric altitude, m.
#[must_use]
pub fn geopotential(geometric: f64) -> f64 {
    EARTH_RADIUS * geometric / (EARTH_RADIUS + geometric)
}

/// Geometric altitude of a geopotential one, m.
#[must_use]
pub fn geometric(geopotential: f64) -> f64 {
    EARTH_RADIUS * geopotential / (EARTH_RADIUS - geopotential)
}

/// Pressure `dh` metres above the base of a layer whose base pressure and temperature are
/// `p_base` and `t_base` and whose lapse rate is `lapse` (K/m).
fn layer_pressure(p_base: f64, t_base: f64, lapse: f64, dh: f64) -> f64 {
    if lapse.abs() < 1e-12 {
        p_base * (-G0 * dh / (R_AIR * t_base)).exp()
    } else {
        p_base * ((t_base + lapse * dh) / t_base).powf(-G0 / (R_AIR * lapse))
    }
}

/// The standard atmosphere at geopotential altitude `h` (m), `-5000 <= h <= 84852`, with the
/// temperature raised by `delta_t` kelvin over the standard value at the same pressure (the
/// "ISA + ΔT" day airlines quote).
pub fn isa(h: f64, delta_t: f64) -> Result<Air> {
    finite("altitude", h)?;
    finite("temperature offset", delta_t)?;
    if !(-5_000.0..=H_MAX).contains(&h) {
        return domain(format!(
            "the standard atmosphere is defined from -5000 m to {H_MAX} m geopotential, got {h} m"
        ));
    }
    let mut p_base = P0;
    let mut state = (T0, P0);
    for (i, &(h_base, t_base, lapse)) in LAYERS.iter().enumerate() {
        let h_top = LAYERS.get(i + 1).map_or(H_MAX, |l| l.0);
        if h <= h_top || i + 1 == LAYERS.len() {
            let dh = h - h_base;
            state = (
                t_base + lapse * dh,
                layer_pressure(p_base, t_base, lapse, dh),
            );
            break;
        }
        p_base = layer_pressure(p_base, t_base, lapse, h_top - h_base);
    }
    let temperature = state.0 + delta_t;
    if temperature <= 0.0 {
        return domain("the temperature offset brings the air to absolute zero");
    }
    let pressure = state.1;
    let density = pressure / (R_AIR * temperature);
    let viscosity = sutherland_viscosity(temperature);
    Ok(Air {
        altitude: h,
        temperature,
        pressure,
        density,
        speed_of_sound: (GAMMA_AIR * R_AIR * temperature).sqrt(),
        viscosity,
        kinematic_viscosity: viscosity / density,
    })
}

/// The standard atmosphere at a geometric altitude `z` (m).
pub fn isa_geometric(z: f64) -> Result<Air> {
    finite("altitude", z)?;
    isa(geopotential(z), 0.0)
}

/// The standard-atmosphere geopotential altitude where the pressure is `p` (Pa): the
/// "pressure altitude" an altimeter set to 1013.25 hPa reads.
pub fn pressure_altitude(p: f64) -> Result<f64> {
    positive("pressure", p)?;
    let low = isa(H_MAX, 0.0)?.pressure;
    let high = isa(-5_000.0, 0.0)?.pressure;
    if p < low || p > high {
        return domain(format!(
            "pressure altitude is defined for {low:.3} Pa to {high:.0} Pa, got {p} Pa"
        ));
    }
    crate::solve::brent(
        |h| isa(h, 0.0).map_or(f64::NAN, |a| a.pressure) - p,
        -5_000.0,
        H_MAX,
        1e-6,
    )
}

/// The standard-atmosphere geopotential altitude with density `rho` (kg/m³): the density
/// altitude of a hot day's air.
pub fn density_altitude(rho: f64) -> Result<f64> {
    positive("density", rho)?;
    let low = isa(H_MAX, 0.0)?.density;
    let high = isa(-5_000.0, 0.0)?.density;
    if rho < low || rho > high {
        return domain(format!(
            "density altitude is defined for {low:.3e} to {high:.4} kg/m³, got {rho}"
        ));
    }
    crate::solve::brent(
        |h| isa(h, 0.0).map_or(f64::NAN, |a| a.density) - rho,
        -5_000.0,
        H_MAX,
        1e-6,
    )
}

/// Speeds of one flight condition: what an airspeed indicator, the true speed and the Mach
/// number each say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Airspeeds {
    /// True airspeed, m/s.
    pub tas: f64,
    /// Equivalent airspeed `V √σ`, m/s: the speed at sea level with the same dynamic pressure.
    pub eas: f64,
    /// Calibrated airspeed, m/s: what a pitot-static indicator reads (compressibility included).
    pub cas: f64,
    /// Mach number.
    pub mach: f64,
    /// Dynamic pressure `q = ½ρV²`, Pa.
    pub dynamic_pressure: f64,
    /// Impact pressure `p_t − p` (isentropic below Mach 1, Rayleigh pitot above), Pa.
    pub impact_pressure: f64,
}

/// The airspeeds of true airspeed `tas` (m/s) in air `air`.
pub fn airspeeds_from_tas(air: &Air, tas: f64) -> Result<Airspeeds> {
    finite("airspeed", tas)?;
    let tas = tas.abs();
    let mach = air.mach(tas);
    let qc = impact_pressure(air.pressure, mach)?;
    Ok(Airspeeds {
        tas,
        eas: tas * air.sigma().sqrt(),
        cas: cas_from_impact(qc)?,
        mach,
        dynamic_pressure: air.dynamic_pressure(tas),
        impact_pressure: qc,
    })
}

/// The airspeeds of Mach number `mach` in air `air`.
pub fn airspeeds_from_mach(air: &Air, mach: f64) -> Result<Airspeeds> {
    finite("Mach number", mach)?;
    airspeeds_from_tas(air, mach.abs() * air.speed_of_sound)
}

/// Impact pressure `q_c = p_t − p` a pitot tube measures at Mach `m` in air of static pressure `p`.
fn impact_pressure(p: f64, m: f64) -> Result<f64> {
    let g = GAMMA_AIR;
    if m < 1.0 {
        Ok(p * ((1.0 + 0.5 * (g - 1.0) * m * m).powf(g / (g - 1.0)) - 1.0))
    } else {
        // Rayleigh pitot formula: total pressure behind the normal shock in front of the tube.
        let a = ((g + 1.0) * m * m / 2.0).powf(g / (g - 1.0));
        let b = ((2.0 * g * m * m - (g - 1.0)) / (g + 1.0)).powf(-1.0 / (g - 1.0));
        Ok(p * (a * b - 1.0))
    }
}

/// Calibrated airspeed for an impact pressure, from the sea-level standard atmosphere.
fn cas_from_impact(qc: f64) -> Result<f64> {
    let a0 = (GAMMA_AIR * R_AIR * T0).sqrt();
    // Invert q_c(M) at sea level: q_c/p0 is monotonic in M.
    let target = qc / P0;
    if target < 0.0 {
        return domain("the impact pressure is negative");
    }
    let m = crate::solve::brent(
        |m| impact_pressure(1.0, m).unwrap_or(f64::NAN) - target,
        0.0,
        50.0,
        1e-12,
    )?;
    Ok(m * a0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, rel: f64) -> bool {
        ((a - b) / b).abs() < rel
    }

    #[test]
    fn sea_level_is_the_standard_day() {
        let a = isa(0.0, 0.0).unwrap();
        assert!(close(a.pressure, 101_325.0, 1e-12));
        assert!(close(a.temperature, 288.15, 1e-12));
        assert!(close(a.density, 1.225, 1e-3));
        assert!(close(a.speed_of_sound, 340.294, 1e-5));
        assert!(close(a.viscosity, 1.7894e-5, 1e-3));
    }

    #[test]
    fn layer_boundaries_match_the_standard_tables() {
        // ISO 2533 / ICAO Doc 7488 table values (Pa).
        for (h, p, t) in [
            (11_000.0, 22_632.06, 216.65),
            (20_000.0, 5_474.889, 216.65),
            (32_000.0, 868.0187, 228.65),
            (47_000.0, 110.9063, 270.65),
            (51_000.0, 66.938_87, 270.65),
            (71_000.0, 3.956_420, 214.65),
        ] {
            let a = isa(h, 0.0).unwrap();
            assert!(close(a.pressure, p, 2e-5), "p at {h}: {}", a.pressure);
            assert!(close(a.temperature, t, 1e-12), "T at {h}");
        }
        let top = isa(H_MAX, 0.0).unwrap();
        assert!(close(top.pressure, 0.373_38, 1e-3), "{}", top.pressure);
        assert!(close(top.temperature, 186.946, 1e-4), "{}", top.temperature);
    }

    #[test]
    fn density_in_the_troposphere_and_a_few_in_between() {
        let a = isa(5_000.0, 0.0).unwrap();
        assert!(close(a.pressure, 54_019.9, 1e-4));
        assert!(close(a.density, 0.736_12, 1e-4));
        assert!(close(isa(11_000.0, 0.0).unwrap().density, 0.363_918, 1e-4));
    }

    #[test]
    fn a_hot_day_thins_the_air_at_the_same_pressure() {
        let std = isa(0.0, 0.0).unwrap();
        let hot = isa(0.0, 15.0).unwrap();
        assert!(close(hot.pressure, std.pressure, 1e-12));
        assert!(close(hot.density, std.density * 288.15 / 303.15, 1e-12));
        // Density altitude of ISA+15 at sea level: about 120 ft per degree, 550 m.
        let da = density_altitude(hot.density).unwrap();
        assert!((500.0..600.0).contains(&da), "{da}");
    }

    #[test]
    fn geometric_and_geopotential_altitudes_convert_back_and_forth() {
        assert!(close(geopotential(11_019.0), 11_000.0, 1e-4));
        let z = 50_000.0;
        assert!(close(geometric(geopotential(z)), z, 1e-12));
    }

    #[test]
    fn pressure_altitude_inverts_the_atmosphere() {
        let a = isa(7_500.0, 0.0).unwrap();
        assert!((pressure_altitude(a.pressure).unwrap() - 7_500.0).abs() < 1e-3);
    }

    #[test]
    fn calibrated_equals_true_airspeed_at_sea_level_and_differs_aloft() {
        let sl = isa(0.0, 0.0).unwrap();
        let s = airspeeds_from_tas(&sl, 100.0).unwrap();
        assert!(close(s.cas, 100.0, 1e-9), "{}", s.cas);
        assert!(close(s.eas, 100.0, 1e-3));
        // At 11 km, Mach 0.8: TAS 236 m/s, EAS = TAS sqrt(sigma), CAS from the impact pressure.
        let hi = isa(11_000.0, 0.0).unwrap();
        let s = airspeeds_from_mach(&hi, 0.8).unwrap();
        assert!(close(s.tas, 0.8 * 295.07, 1e-3));
        assert!((s.eas - 128.7).abs() < 0.3, "{}", s.eas);
        assert!((s.cas - 136.4).abs() < 0.5, "{}", s.cas);
    }

    #[test]
    fn the_pitot_formula_is_continuous_through_mach_one() {
        let lo = impact_pressure(1.0, 0.999_999).unwrap();
        let hi = impact_pressure(1.0, 1.000_001).unwrap();
        assert!((lo - hi).abs() < 1e-5, "{lo} {hi}");
        assert!(close(impact_pressure(1.0, 1.0).unwrap(), 0.892_93, 1e-4));
    }

    #[test]
    fn altitudes_outside_the_model_are_refused() {
        assert!(isa(90_000.0, 0.0).is_err());
        assert!(isa(f64::NAN, 0.0).is_err());
        assert!(isa(0.0, -400.0).is_err());
    }
}
