//! What sets the realizable k-ε model apart from the standard one.
//!
//! From T.-H. Shih, W. W. Liou, A. Shabbir, Z. Yang and J. Zhu, "A new k-ε eddy viscosity model
//! for high Reynolds number turbulent flows", Computers & Fluids 24 (1995) 227-238, also NASA
//! TM-106721: `ν_t = Cμ k²/ε` with a `Cμ` that falls as the flow is strained or turns, so that no
//! normal stress goes negative, and an ε equation whose source follows the strain and not the
//! production of k.

use vortia_foamfile::Dictionary;
use vortia_fv::stress::Tensor;

/// The coefficients, under the names OpenFOAM reads them with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Realizable {
    /// `A0` of the paper: `1/A0` is `Cμ` in a fluid at rest.
    pub(crate) a0: f64,
}

/// What the model takes from the velocity gradient of a cell.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Strain {
    /// `S = √(2 S_ij S_ij)`.
    rate: f64,
    /// `A_s U*`, with `U* = √(S_ij S_ij + Ω_ij Ω_ij)`.
    turning: f64,
}

impl Realizable {
    pub(crate) fn read(d: Option<&Dictionary>) -> Self {
        Self {
            a0: d.and_then(|d| d.scalar("A0")).unwrap_or(4.0),
        }
    }

    /// `Cμ = 1 / (A0 + A_s U* k/ε)`.
    pub(crate) fn cmu(&self, strain: Strain, k: f64, epsilon: f64) -> f64 {
        1.0 / (self.a0 + strain.turning * k / epsilon)
    }

    /// `C1 S`, what the source of ε is per unit of ε: `C1 = max(0.43, η/(η + 5))`, `η = S k/ε`.
    pub(crate) fn growth(strain: Strain, k: f64, epsilon: f64) -> f64 {
        let eta = strain.rate * k / epsilon;
        (eta / (eta + 5.0)).max(0.43) * strain.rate
    }
}

impl Strain {
    pub(crate) fn of(gradient: &Tensor) -> Self {
        let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = *gradient;
        // The paper's S is of a flow without divergence; what a cell has left of it is taken out.
        let third = (xx + yy + zz) / 3.0;
        let (a, b, c) = (xx - third, yy - third, zz - third);
        let (d, e, f) = (0.5 * (xy + yx), 0.5 * (xz + zx), 0.5 * (yz + zy));
        let strain = a * a + b * b + c * c + 2.0 * (d * d + e * e + f * f);
        let spin = 0.5 * ((xy - yx).powi(2) + (xz - zx).powi(2) + (yz - zy).powi(2));
        // S_ij S_jk S_ki is three times the determinant where the trace is zero.
        let cubed = 3.0 * (a * (b * c - f * f) - d * (d * c - f * e) + e * (d * f - b * e));
        let w = if strain > 0.0 {
            cubed / (strain * strain.sqrt())
        } else {
            0.0
        };
        let six = 6.0_f64.sqrt();
        let angle = (six * w).clamp(-1.0, 1.0).acos() / 3.0;
        Self {
            rate: (2.0 * strain).sqrt(),
            turning: six * angle.cos() * (strain + spin).sqrt(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: Realizable = Realizable { a0: 4.0 };

    /// In simple shear W is zero, so A_s = √6 cos 30° and U* is the shear itself: at the ratio
    /// S k/ε = 3.3 of an equilibrium boundary layer, Cμ comes back as the 0.09 of the standard model.
    #[test]
    fn simple_shear_gives_back_the_cmu_of_a_boundary_layer() {
        let shear = Strain::of(&[[0.0, 0.0, 0.0], [7.0, 0.0, 0.0], [0.0, 0.0, 0.0]]);
        assert!((shear.rate - 7.0).abs() < 1e-12);
        let a_s = 6.0_f64.sqrt() * (std::f64::consts::PI / 6.0).cos();
        assert!((shear.turning - a_s * 7.0).abs() < 1e-12);
        let cmu = MODEL.cmu(shear, 3.3 / 7.0, 1.0);
        assert!((cmu - 0.09).abs() < 0.002, "{cmu}");
    }

    /// The strained shear of Tavoularis and Corrsin, S k/ε = 6: the paper gives about 0.06, where
    /// 0.05 was measured and the standard model keeps 0.09.
    #[test]
    fn strong_shear_lowers_cmu_as_the_paper_says() {
        let shear = Strain::of(&[[0.0; 3], [6.0, 0.0, 0.0], [0.0; 3]]);
        assert!((MODEL.cmu(shear, 1.0, 1.0) - 0.06).abs() < 0.001);
    }

    /// A fluid at rest and one that turns like a solid have no strain to feed ε.
    #[test]
    fn rest_and_solid_rotation_do_not_feed_the_dissipation() {
        let rest = Strain::of(&[[0.0; 3]; 3]);
        assert_eq!(MODEL.cmu(rest, 1.0, 1.0), 0.25);
        let turning = Strain::of(&[[0.0, 3.0, 0.0], [-3.0, 0.0, 0.0], [0.0; 3]]);
        assert_eq!(Realizable::growth(turning, 1.0, 1.0), 0.0);
        assert!(MODEL.cmu(turning, 1.0, 1.0) < 0.25);
    }

    /// The normal stress along the strongest stretching, `2/3 k - 2 ν_t S_xx`, never goes negative,
    /// however strong it is; with the constant 0.09 it does from S k/ε = 3.7 on.
    #[test]
    fn no_normal_stress_goes_negative() {
        for a in [0.1, 1.0, 10.0, 1e3, 1e6] {
            for g in [
                [[a, 0.0, 0.0], [0.0, -0.5 * a, 0.0], [0.0, 0.0, -0.5 * a]],
                [[0.5 * a, 0.0, 0.0], [0.0, 0.5 * a, 0.0], [0.0, 0.0, -a]],
                [[a, 0.0, 0.0], [0.0, -a, 0.0], [0.0; 3]],
            ] {
                let largest = f64::max(g[0][0], g[1][1]);
                let nut = MODEL.cmu(Strain::of(&g), 1.0, 1.0);
                assert!(2.0 / 3.0 - 2.0 * nut * largest >= 0.0, "{a}: {nut}");
            }
        }
    }

    /// C1 follows the strain and has a floor of 0.43.
    #[test]
    fn the_source_of_the_dissipation_follows_the_strain() {
        let shear = |s: f64| Strain::of(&[[0.0, 0.0, 0.0], [s, 0.0, 0.0], [0.0; 3]]);
        assert!((Realizable::growth(shear(1.0), 1.0, 1.0) - 0.43).abs() < 1e-12);
        assert!((Realizable::growth(shear(15.0), 1.0, 1.0) - 0.75 * 15.0).abs() < 1e-9);
    }
}
