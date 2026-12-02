// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the two fluids most calculations start from: air as an ideal gas and liquid
//! water at atmospheric pressure.
//!
//! * Air: ideal-gas density, Sutherland's law for viscosity, the Sutherland-type conductivity
//!   fit, and a quadratic specific heat (valid 200–700 K).
//! * Water: Kell's density formula, Vogel's viscosity equation, and fits to the saturated-liquid
//!   conductivity and specific heat (0–100 °C).
//!
//! The fits reproduce the usual handbook tables within a fraction of a per cent, enough for
//! Reynolds, Prandtl and Rayleigh numbers; the tests quote the values they are compared with.

use crate::{Result, domain, positive};

/// Specific gas constant of dry air, J/(kg K).
pub const R_AIR: f64 = 287.052_87;
/// Standard gravity, m/s².
pub const G0: f64 = 9.806_65;

/// The properties a correlation needs from a fluid at one state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fluid {
    /// Temperature, K.
    pub temperature: f64,
    /// Density, kg/m³.
    pub density: f64,
    /// Dynamic viscosity, Pa s.
    pub viscosity: f64,
    /// Thermal conductivity, W/(m K).
    pub conductivity: f64,
    /// Specific heat at constant pressure, J/(kg K).
    pub cp: f64,
}

impl Fluid {
    /// Kinematic viscosity `μ/ρ`, m²/s.
    pub fn kinematic_viscosity(&self) -> f64 {
        self.viscosity / self.density
    }

    /// Thermal diffusivity `k/(ρ cp)`, m²/s.
    pub fn diffusivity(&self) -> f64 {
        self.conductivity / (self.density * self.cp)
    }

    /// Prandtl number `μ cp / k`.
    pub fn prandtl(&self) -> f64 {
        self.viscosity * self.cp / self.conductivity
    }

    /// Reynolds number `ρ V L / μ` for a speed and a length.
    pub fn reynolds(&self, speed: f64, length: f64) -> f64 {
        self.density * speed * length / self.viscosity
    }
}

/// Dry air at absolute pressure `p` (Pa) and temperature `t` (K), 200–700 K.
pub fn air(t: f64, p: f64) -> Result<Fluid> {
    positive("pressure", p)?;
    if !(200.0..=700.0).contains(&t) {
        return domain(format!(
            "the air property fits hold for 200–700 K, got {t} K"
        ));
    }
    Ok(Fluid {
        temperature: t,
        density: p / (R_AIR * t),
        viscosity: 1.458e-6 * t.powf(1.5) / (t + 110.4),
        conductivity: 2.648e-3 * t.powf(1.5) / (t + 245.4 * 10f64.powf(-12.0 / t)),
        cp: 1030.5 - 0.199_75 * t + 3.973_4e-4 * t * t,
    })
}

/// Speed of sound in air, `√(γ R T)` with `γ = 1.4`, m/s.
pub fn air_sound_speed(t: f64) -> Result<f64> {
    positive("temperature", t)?;
    Ok((1.4 * R_AIR * t).sqrt())
}

/// Liquid water at atmospheric pressure and temperature `t` (K), 273.15–373.15 K.
pub fn water(t: f64) -> Result<Fluid> {
    let c = t - 273.15;
    if !(-0.01..=100.01).contains(&c) {
        return domain(format!(
            "the water property fits hold for 0–100 °C, got {c:.2} °C"
        ));
    }
    let density =
        (999.839_52 + 16.945_176 * c - 7.987_040_1e-3 * c.powi(2) - 46.170_461e-6 * c.powi(3)
            + 105.563_02e-9 * c.powi(4)
            - 280.542_53e-12 * c.powi(5))
            / (1.0 + 16.879_850e-3 * c);
    let viscosity = 2.414e-5 * 10f64.powf(247.8 / (t - 140.0));
    let conductivity = 0.5650 + 1.756e-3 * c - 6.46e-6 * c * c;
    let x = c / 100.0;
    let cp = 4_216.899_3 - 303.763_4 * x + 790.926_6 * x.powi(2) - 823.892_8 * x.powi(3)
        + 336.247_1 * x.powi(4);
    Ok(Fluid {
        temperature: t,
        density,
        viscosity,
        conductivity,
        cp,
    })
}

/// Saturation pressure of water (Antoine/Magnus-type fit, Pa), 0–100 °C. Used for boiling and
/// cavitation margins.
pub fn water_vapour_pressure(t: f64) -> Result<f64> {
    let c = t - 273.15;
    if !(-0.01..=100.01).contains(&c) {
        return domain(format!(
            "the vapour pressure fit holds for 0–100 °C, got {c:.2} °C"
        ));
    }
    // Antoine with Pa and °C: log10(p/mmHg) = 8.07131 - 1730.63 / (233.426 + C), 1–100 °C.
    let mm_hg = 10f64.powf(8.071_31 - 1730.63 / (233.426 + c));
    Ok(mm_hg * 133.322_368)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol * b.abs(),
            "{a} vs {b} (relative tolerance {tol})"
        );
    }

    #[test]
    fn air_at_300_k_matches_the_handbook() {
        // Incropera Table A.4, 300 K, 1 atm: cp 1007, mu 184.6e-7, k 0.0263, Pr 0.707; the ideal-gas
        // density at 300 K is 101325 / (287.05 * 300) = 1.1766 (the table's 1.1614 is rounded older data).
        let a = air(300.0, 101_325.0).unwrap();
        close(a.density, 1.1766, 1e-4);
        close(a.cp, 1007.0, 3e-3);
        close(a.viscosity, 184.6e-7, 3e-3);
        close(a.conductivity, 0.0263, 5e-3);
        close(a.prandtl(), 0.707, 1e-2);
    }

    #[test]
    fn air_at_600_k_matches_the_handbook() {
        // Incropera: 600 K, mu 305.8e-7, k 0.0469, cp 1051.
        let a = air(600.0, 101_325.0).unwrap();
        close(a.viscosity, 305.8e-7, 2e-2);
        close(a.conductivity, 0.0469, 1.5e-2);
        close(a.cp, 1051.0, 1e-2);
    }

    #[test]
    fn air_rejects_states_outside_the_fits() {
        assert!(air(100.0, 101_325.0).is_err());
        assert!(air(300.0, -1.0).is_err());
        assert!(air(f64::NAN, 101_325.0).is_err());
        close(air_sound_speed(288.15).unwrap(), 340.294, 1e-4);
    }

    #[test]
    fn water_density_and_viscosity_match_the_tables() {
        close(water(277.13).unwrap().density, 999.972, 1e-5);
        close(water(293.15).unwrap().density, 998.207, 1e-5);
        close(water(373.15).unwrap().density, 958.35, 1e-3);
        close(water(293.15).unwrap().viscosity, 1.002e-3, 3e-3);
        close(water(373.15).unwrap().viscosity, 2.82e-4, 2e-2);
    }

    #[test]
    fn water_conductivity_and_specific_heat_match_the_tables() {
        let w = water(293.15).unwrap();
        close(w.conductivity, 0.598, 5e-3);
        close(w.cp, 4181.8, 1e-3);
        close(w.prandtl(), 7.0, 3e-2);
        close(water(373.15).unwrap().cp, 4215.9, 1e-3);
        close(water(373.15).unwrap().conductivity, 0.679, 1e-2);
        assert!(water(380.0).is_err());
        assert!(water(250.0).is_err());
    }

    #[test]
    fn vapour_pressure_hits_the_boiling_point_and_room_temperature() {
        close(water_vapour_pressure(373.15).unwrap(), 101_325.0, 5e-3);
        close(water_vapour_pressure(293.15).unwrap(), 2_339.0, 1e-2);
    }

    #[test]
    fn derived_numbers_are_consistent() {
        let w = water(293.15).unwrap();
        close(w.kinematic_viscosity(), w.viscosity / w.density, 1e-12);
        close(w.reynolds(1.0, 0.1), w.density * 0.1 / w.viscosity, 1e-12);
        close(w.diffusivity(), w.conductivity / (w.density * w.cp), 1e-12);
    }
}
