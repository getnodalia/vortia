// SPDX-License-Identifier: MIT OR Apache-2.0
//! The temperature next to a wall whose cells do not reach the viscous
//! sublayer.
//!
//! The velocity's wall function gives the stress from the cell's `y⁺`. The
//! heat needs its own law, because the layer that heat crosses by conduction
//! alone is not as thick as the one momentum crosses by viscosity: it is
//! thinner than the viscous one in water and oils (`Pr > 1`) and thicker in
//! gases. Next to the wall `T⁺ = Pr y⁺`; beyond the layer
//!
//! `T⁺ = Prt (ln(E y⁺)/κ + P)`,
//! `P = 9.24 [(Pr/Prt)^¾ − 1] [1 + 0.28 exp(−0.007 Pr/Prt)]`,
//!
//! with the resistance `P` of the conduction layer after C. L. V. Jayatilleke
//! (Progress in Heat and Mass Transfer 1, 1969). The two meet at a `y⁺` that
//! depends on `Pr`. With `P = 0` the law is the velocity's own: that is what
//! `ν_t,w/Prt` amounts to, and in water it takes out twice the heat.

/// The temperature law of a wall for one fluid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WallHeat {
    pr: f64,
    prt: f64,
    kappa: f64,
    e: f64,
    /// Jayatilleke's `P`.
    resistance: f64,
    /// The `y⁺` where conduction hands over to the log law.
    crossover: f64,
}

impl WallHeat {
    /// The law for a laminar Prandtl number `pr` and a turbulent `prt`, on a
    /// wall whose velocity law has `kappa` and `e`.
    pub(crate) fn new(pr: f64, prt: f64, kappa: f64, e: f64) -> Self {
        let ratio = pr / prt;
        let resistance = 9.24 * (ratio.powf(0.75) - 1.0) * (1.0 + 0.28 * (-0.007 * ratio).exp());
        let mut law = Self {
            pr,
            prt,
            kappa,
            e,
            resistance,
            crossover: 0.0,
        };
        law.crossover = law.find_crossover();
        law
    }

    /// `T⁺` of the log law, which has a meaning only where it is positive.
    fn log_law(&self, y_plus: f64) -> f64 {
        self.prt * ((self.e * y_plus).ln() / self.kappa + self.resistance)
    }

    /// The last `y⁺` where the log law is not above `Pr y⁺`: from there on
    /// `Pr y⁺` grows faster. Zero when the log law is never the larger, as in
    /// a liquid metal it can be.
    fn find_crossover(&self) -> f64 {
        let excess = |y: f64| self.pr * y - self.log_law(y);
        // The difference is smallest where the slopes are equal.
        let mut low = self.prt / (self.kappa * self.pr);
        if excess(low) >= 0.0 {
            return 0.0;
        }
        let mut high = low;
        for _ in 0..200 {
            high *= 2.0;
            if excess(high) > 0.0 {
                break;
            }
        }
        for _ in 0..100 {
            let middle = 0.5 * (low + high);
            if excess(middle) > 0.0 {
                high = middle;
            } else {
                low = middle;
            }
        }
        high
    }

    /// `α_eff/ν` on a wall face whose cell is at `y_plus`: `y⁺/T⁺`.
    pub(crate) fn diffusivity(&self, y_plus: f64) -> f64 {
        let conduction = 1.0 / self.pr;
        if y_plus.is_finite() && y_plus > self.crossover {
            let t_plus = self.log_law(y_plus);
            if t_plus > 0.0 {
                // Turbulence never insulates: the wall conducts at least as the fluid does.
                return (y_plus / t_plus).max(conduction);
            }
        }
        conduction
    }
}

/// The `y⁺` at which Spalding's law gives `ratio = y⁺/u⁺`, which on a wall
/// face is `(ν + ν_t,w)/ν`. It grows from 1 without bound, so each ratio has
/// one `y⁺`; 0 for a ratio that is not above 1.
pub(crate) fn spalding_y_plus(ratio: f64, kappa: f64, e: f64) -> f64 {
    if !(ratio.is_finite() && ratio > 1.0) {
        return 0.0;
    }
    let y_plus = |u: f64| {
        let ku = (kappa * u).min(50.0);
        u + (ku.exp() - 1.0 - ku * (1.0 + 0.5 * ku) - ku * ku * ku / 6.0) / e
    };
    let (mut low, mut high) = (0.0, 50.0 / kappa);
    for _ in 0..100 {
        let u = 0.5 * (low + high);
        if y_plus(u) > ratio * u {
            high = u;
        } else {
            low = u;
        }
    }
    y_plus(0.5 * (low + high))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn water() -> WallHeat {
        WallHeat::new(6.0, 0.85, 0.41, 9.8)
    }

    /// B. A. Kader's fit of measured temperature profiles (Int. J. Heat Mass
    /// Transfer 24, 1981), which owes nothing to this law.
    fn kader(pr: f64, y: f64) -> f64 {
        let beta = (3.85 * pr.cbrt() - 1.3).powi(2) + 2.12 * pr.ln();
        let g = 0.01 * (pr * y).powi(4) / (1.0 + 5.0 * pr.powi(3) * y);
        pr * y * (-g).exp() + (2.12 * (1.0 + y).ln() + beta) * (-1.0 / g).exp()
    }

    #[test]
    fn the_law_agrees_with_the_measured_profiles_from_air_to_oil() {
        for pr in [0.7, 1.0, 3.0, 6.0, 10.0, 50.0, 100.0] {
            let law = WallHeat::new(pr, 0.85, 0.41, 9.8);
            for y in [40.0, 100.0, 300.0, 1000.0] {
                let ours = y / law.diffusivity(y);
                let measured = kader(pr, y);
                assert!(
                    (ours / measured - 1.0).abs() < 0.12,
                    "Pr {pr}, y+ {y}: T+ {ours} and {measured}"
                );
            }
        }
    }

    #[test]
    fn next_to_the_wall_the_heat_is_conducted() {
        assert!((water().diffusivity(0.5) - 1.0 / 6.0).abs() < 1e-15);
        assert!((water().diffusivity(0.0) - 1.0 / 6.0).abs() < 1e-15);
        assert!((water().diffusivity(f64::NAN) - 1.0 / 6.0).abs() < 1e-15);
    }

    /// The conduction layer is thinner than the viscous one (11.5) in water, thicker in air, and
    /// the law has no jump where it ends.
    #[test]
    fn the_layers_meet_where_the_fluid_says() {
        let air = WallHeat::new(0.7, 0.85, 0.41, 9.8);
        assert!((6.5..8.0).contains(&water().crossover), "{:?}", water());
        assert!((11.6..14.0).contains(&air.crossover), "{air:?}");
        for law in [water(), air] {
            let (below, above) = (law.crossover * (1.0 - 1e-9), law.crossover * (1.0 + 1e-9));
            assert!((law.diffusivity(below) / law.diffusivity(above) - 1.0).abs() < 1e-6);
        }
    }

    /// With the two Prandtl numbers equal the heat follows the velocity's law.
    #[test]
    fn with_equal_prandtl_numbers_the_law_is_the_velocity_s() {
        let law = WallHeat::new(0.85, 0.85, 0.41, 9.8);
        let y = 100.0_f64;
        let velocity = y * 0.41 / (9.8 * y).ln();
        assert!((law.diffusivity(y) * 0.85 / velocity - 1.0).abs() < 1e-12);
    }

    /// A liquid metal conducts so well that turbulence adds little near the wall.
    #[test]
    fn a_liquid_metal_keeps_at_least_its_conduction() {
        for pr in [1e-4, 0.004, 0.025] {
            let law = WallHeat::new(pr, 0.85, 0.41, 9.8);
            for y in [1.0, 30.0, 300.0, 3000.0, 1e7] {
                let a = law.diffusivity(y);
                assert!(a.is_finite() && a >= 1.0 / pr, "Pr {pr}, y+ {y}: {a}");
            }
        }
    }

    #[test]
    fn spalding_s_law_is_inverted() {
        let (kappa, e) = (0.41, 9.8);
        assert_eq!(spalding_y_plus(1.0, kappa, e), 0.0);
        assert_eq!(spalding_y_plus(f64::NAN, kappa, e), 0.0);
        // Far from the wall it is the log law.
        for y in [100.0_f64, 1000.0] {
            let u = (e * y).ln() / kappa;
            let found = spalding_y_plus(y / u, kappa, e);
            assert!((found / y - 1.0).abs() < 0.05, "{y}: {found}");
        }
        // Inside the viscous layer the ratio hardly leaves 1.
        assert!(spalding_y_plus(1.001, kappa, e) < 5.0);
    }
}
