// SPDX-License-Identifier: GPL-3.0-or-later
//! Wing and airfoil aerodynamics: thin-airfoil theory for the NACA four-digit family, the
//! Glauert lifting line for a finite wing, and the parabolic drag polar with the flight
//! performance it implies.

use crate::solve::solve_linear;
use crate::{Result, domain, finite, non_negative, positive};
use std::f64::consts::PI;

// ----------------------------------------------------------------------------------------
// Thin-airfoil theory
// ----------------------------------------------------------------------------------------

/// The aerodynamics of a thin cambered airfoil (`cl = 2π (α − α_L0)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThinAirfoil {
    /// Zero-lift angle of attack, rad (negative for positive camber).
    pub alpha_l0: f64,
    /// Lift-curve slope, per rad (`2π`).
    pub cl_alpha: f64,
    /// Moment coefficient about the quarter chord (independent of angle of attack).
    pub cm_c4: f64,
}

impl ThinAirfoil {
    /// Section lift coefficient at angle of attack `alpha` (rad).
    #[must_use]
    pub fn cl(&self, alpha: f64) -> f64 {
        self.cl_alpha * (alpha - self.alpha_l0)
    }

    /// Centre of pressure as a fraction of the chord behind the leading edge at angle `alpha`
    /// (`None` at zero lift).
    #[must_use]
    pub fn x_cp(&self, alpha: f64) -> Option<f64> {
        let cl = self.cl(alpha);
        (cl.abs() > 1e-9).then_some(0.25 - self.cm_c4 / cl)
    }
}

/// Thin-airfoil theory of the camber line of a NACA four-digit airfoil: maximum camber `m`
/// (fraction of the chord, e.g. 0.02) at chordwise position `p` (e.g. 0.4). `m = 0` is the
/// symmetric section.
pub fn naca4_thin(m: f64, p: f64) -> Result<ThinAirfoil> {
    non_negative("maximum camber", m)?;
    if m > 0.0 && !(p > 0.0 && p < 1.0) {
        return domain(format!(
            "the position of maximum camber must be between 0 and 1, got {p}"
        ));
    }
    if m > 0.3 {
        return domain("a maximum camber above 30 % of the chord is outside the NACA family");
    }
    // dz/dx of the mean camber line.
    let slope = |x: f64| -> f64 {
        if m == 0.0 {
            0.0
        } else if x < p {
            2.0 * m / (p * p) * (p - x)
        } else {
            2.0 * m / ((1.0 - p) * (1.0 - p)) * (p - x)
        }
    };
    // Simpson's rule in θ with x = (1 - cos θ)/2; the slope jumps at x = p, so split there.
    let theta_p = (1.0 - 2.0 * p).acos();
    let integrate = |f: &dyn Fn(f64) -> f64| -> f64 {
        let part = |a: f64, b: f64| -> f64 {
            let n = 2000;
            let h = (b - a) / f64::from(n);
            let mut s = f(a) + f(b);
            for i in 1..n {
                let w = if i % 2 == 1 { 4.0 } else { 2.0 };
                s += w * f(a + f64::from(i) * h);
            }
            s * h / 3.0
        };
        if m == 0.0 {
            0.0
        } else {
            part(0.0, theta_p) + part(theta_p, PI)
        }
    };
    let dz = |th: f64| slope(0.5 * (1.0 - th.cos()));
    let i0 = integrate(&dz);
    let i1 = integrate(&|th: f64| dz(th) * th.cos());
    let i2 = integrate(&|th: f64| dz(th) * (2.0 * th).cos());
    // α_L0 = -(1/π) ∫ dz/dx (cos θ - 1) dθ; A1 = (2/π) ∫ dz/dx cos θ dθ, A2 likewise with cos 2θ.
    let alpha_l0 = -(i1 - i0) / PI;
    let a1 = 2.0 / PI * i1;
    let a2 = 2.0 / PI * i2;
    Ok(ThinAirfoil {
        alpha_l0,
        cl_alpha: 2.0 * PI,
        cm_c4: PI / 4.0 * (a2 - a1),
    })
}

// ----------------------------------------------------------------------------------------
// Glauert lifting line
// ----------------------------------------------------------------------------------------

/// The shape of the wing in plan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Planform {
    /// Elliptic chord distribution (minimum induced drag).
    Elliptical {
        /// Root chord, m.
        root_chord: f64,
    },
    /// Linear chord from `root_chord` to `tip_chord` (a rectangle when they are equal).
    Tapered {
        /// Root chord, m.
        root_chord: f64,
        /// Tip chord, m.
        tip_chord: f64,
    },
}

/// A straight wing for the lifting-line solution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wing {
    /// Span, m.
    pub span: f64,
    /// Plan shape.
    pub planform: Planform,
    /// Section lift-curve slope, per rad (`2π` in thin-airfoil theory).
    pub a0: f64,
    /// Zero-lift angle at the root section, rad.
    pub alpha_l0_root: f64,
    /// Zero-lift angle at the tip section, rad.
    pub alpha_l0_tip: f64,
    /// Geometric twist of the tip relative to the root, rad (negative is washout).
    pub twist_tip: f64,
}

impl Wing {
    /// A wing with `2π` section slope, no camber and no twist.
    #[must_use]
    pub fn flat(span: f64, planform: Planform) -> Wing {
        Wing {
            span,
            planform,
            a0: 2.0 * PI,
            alpha_l0_root: 0.0,
            alpha_l0_tip: 0.0,
            twist_tip: 0.0,
        }
    }

    fn check(&self) -> Result<()> {
        positive("span", self.span)?;
        positive("section lift slope", self.a0)?;
        finite("root zero-lift angle", self.alpha_l0_root)?;
        finite("tip zero-lift angle", self.alpha_l0_tip)?;
        finite("twist", self.twist_tip)?;
        match self.planform {
            Planform::Elliptical { root_chord } => {
                positive("root chord", root_chord)?;
            }
            Planform::Tapered {
                root_chord,
                tip_chord,
            } => {
                positive("root chord", root_chord)?;
                positive("tip chord", tip_chord)?;
            }
        }
        Ok(())
    }

    /// Chord at the fraction `eta = |y|/(b/2)` of the semi-span (0 at the root, 1 at the tip), m.
    #[must_use]
    pub fn chord(&self, eta: f64) -> f64 {
        match self.planform {
            Planform::Elliptical { root_chord } => root_chord * (1.0 - eta * eta).max(0.0).sqrt(),
            Planform::Tapered {
                root_chord,
                tip_chord,
            } => root_chord + (tip_chord - root_chord) * eta,
        }
    }

    /// Planform area, m².
    #[must_use]
    pub fn area(&self) -> f64 {
        match self.planform {
            Planform::Elliptical { root_chord } => PI * self.span * root_chord / 4.0,
            Planform::Tapered {
                root_chord,
                tip_chord,
            } => self.span * 0.5 * (root_chord + tip_chord),
        }
    }

    /// Aspect ratio `b²/S`.
    #[must_use]
    pub fn aspect_ratio(&self) -> f64 {
        self.span * self.span / self.area()
    }

    /// Mean aerodynamic chord, m.
    #[must_use]
    pub fn mean_aerodynamic_chord(&self) -> f64 {
        let n = 2000;
        let (mut num, mut den) = (0.0, 0.0);
        for i in 0..n {
            let eta = (f64::from(i) + 0.5) / f64::from(n);
            let c = self.chord(eta);
            num += c * c;
            den += c;
        }
        if den > 0.0 { num / den } else { 0.0 }
    }
}

/// The lifting-line solution at one angle of attack.
#[derive(Debug, Clone, PartialEq)]
pub struct LiftingLine {
    /// Wing lift coefficient `L/(q S)`.
    pub cl: f64,
    /// Induced drag coefficient.
    pub cdi: f64,
    /// Span efficiency factor `e = CL²/(π AR CDi)` (1 for the elliptic loading).
    pub e: f64,
    /// Aspect ratio.
    pub aspect_ratio: f64,
    /// Fourier coefficients of the circulation (odd terms `A1, A3, …`).
    pub coefficients: Vec<f64>,
    /// Spanwise stations as `y/(b/2)` from root (0) to tip (1).
    pub eta: Vec<f64>,
    /// Section lift coefficient at each station.
    pub section_cl: Vec<f64>,
    /// Circulation at each station over its root value (the loading shape; elliptic: `√(1-η²)`).
    pub loading: Vec<f64>,
}

/// Solves the Glauert lifting line of `wing` at angle of attack `alpha` (rad, at the root)
/// with `terms` odd Fourier terms (a few dozen suffice).
pub fn lifting_line(wing: &Wing, alpha: f64, terms: usize) -> Result<LiftingLine> {
    wing.check()?;
    finite("angle of attack", alpha)?;
    if !(1..=200).contains(&terms) {
        return domain(format!("use between 1 and 200 Fourier terms, got {terms}"));
    }
    let b = wing.span;
    let n = terms;
    let theta: Vec<f64> = (1..=n).map(|i| i as f64 * PI / (2.0 * n as f64)).collect();
    let mut a = vec![0.0; n * n];
    let mut rhs = vec![0.0; n];
    for (i, &th) in theta.iter().enumerate() {
        let eta = th.cos();
        let c = wing.chord(eta);
        if c <= 0.0 {
            return domain("the chord vanishes at a collocation station");
        }
        let local = alpha + wing.twist_tip * eta
            - (wing.alpha_l0_root + (wing.alpha_l0_tip - wing.alpha_l0_root) * eta);
        if let Some(r) = rhs.get_mut(i) {
            *r = local;
        }
        for k in 0..n {
            let nn = (2 * k + 1) as f64;
            if let Some(slot) = a.get_mut(i * n + k) {
                *slot = (nn * th).sin() * (4.0 * b / (wing.a0 * c) + nn / th.sin());
            }
        }
    }
    let coefficients = solve_linear(&a, &rhs)?;
    let ar = wing.aspect_ratio();
    let a1 = coefficients.first().copied().unwrap_or(0.0);
    let sum_n_a2: f64 = coefficients
        .iter()
        .enumerate()
        .map(|(k, &ak)| (2 * k + 1) as f64 * ak * ak)
        .sum();
    let cl = PI * ar * a1;
    let cdi = PI * ar * sum_n_a2;
    let e = if cdi.abs() > 1e-300 {
        cl * cl / (PI * ar * cdi)
    } else {
        1.0
    };
    // Distribution along the semi-span, root to tip.
    let m = 41;
    let mut eta = Vec::with_capacity(m);
    let mut section_cl = Vec::with_capacity(m);
    let mut loading = Vec::with_capacity(m);
    let gamma_at = |th: f64| -> f64 {
        coefficients
            .iter()
            .enumerate()
            .map(|(k, &ak)| ak * (((2 * k + 1) as f64) * th).sin())
            .sum()
    };
    let root = gamma_at(PI / 2.0);
    let c_ref = wing.area() / b;
    for i in 0..m {
        let e_i = i as f64 / (m - 1) as f64;
        let th = e_i.acos();
        let g = gamma_at(th);
        let c = wing.chord(e_i);
        eta.push(e_i);
        loading.push(if root.abs() > 1e-300 { g / root } else { 0.0 });
        // L' = ρ V Γ = ½ ρ V² c cl with Γ = 2 b V Σ A_n sin nθ.
        section_cl.push(if c > 1e-12 { 4.0 * b * g / c } else { 0.0 });
    }
    let _ = c_ref;
    Ok(LiftingLine {
        cl,
        cdi,
        e,
        aspect_ratio: ar,
        coefficients,
        eta,
        section_cl,
        loading,
    })
}

/// The wing lift-curve slope `dCL/dα`, per rad, from two lifting-line solutions.
pub fn wing_lift_slope(wing: &Wing, terms: usize) -> Result<f64> {
    let a = lifting_line(wing, 0.0, terms)?;
    let b = lifting_line(wing, 0.1, terms)?;
    Ok((b.cl - a.cl) / 0.1)
}

// ----------------------------------------------------------------------------------------
// Drag polar and flight performance
// ----------------------------------------------------------------------------------------

/// The parabolic drag polar `CD = CD0 + CL²/(π e AR)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragPolar {
    /// Zero-lift drag coefficient.
    pub cd0: f64,
    /// Span (Oswald) efficiency.
    pub e: f64,
    /// Aspect ratio.
    pub aspect_ratio: f64,
}

/// What a wing of a given polar does at best.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BestGlide {
    /// Best lift-to-drag ratio.
    pub l_d_max: f64,
    /// Lift coefficient at which it occurs (`√(CD0 π e AR)`).
    pub cl: f64,
    /// Drag coefficient there (`2 CD0`).
    pub cd: f64,
}

impl DragPolar {
    fn check(&self) -> Result<()> {
        positive("zero-lift drag coefficient", self.cd0)?;
        positive("efficiency", self.e)?;
        positive("aspect ratio", self.aspect_ratio)?;
        Ok(())
    }

    /// The induced-drag factor `K = 1/(π e AR)`.
    #[must_use]
    pub fn k(&self) -> f64 {
        1.0 / (PI * self.e * self.aspect_ratio)
    }

    /// Drag coefficient at lift coefficient `cl`.
    #[must_use]
    pub fn cd(&self, cl: f64) -> f64 {
        self.cd0 + self.k() * cl * cl
    }

    /// The best glide of this polar.
    pub fn best_glide(&self) -> Result<BestGlide> {
        self.check()?;
        let cl = (self.cd0 / self.k()).sqrt();
        Ok(BestGlide {
            l_d_max: 0.5 / (self.cd0 * self.k()).sqrt(),
            cl,
            cd: 2.0 * self.cd0,
        })
    }
}

/// Steady level flight of a weight `weight` (N) on a wing of area `s` (m²) at density `rho`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelFlight {
    /// Lift coefficient needed.
    pub cl: f64,
    /// Drag coefficient.
    pub cd: f64,
    /// Drag, N.
    pub drag: f64,
    /// Power required, W.
    pub power: f64,
    /// Lift to drag ratio.
    pub l_d: f64,
}

/// Level flight at true airspeed `v` (m/s).
pub fn level_flight(
    weight: f64,
    s: f64,
    rho: f64,
    v: f64,
    polar: &DragPolar,
) -> Result<LevelFlight> {
    positive("weight", weight)?;
    positive("wing area", s)?;
    positive("density", rho)?;
    positive("airspeed", v)?;
    polar.check()?;
    let q = 0.5 * rho * v * v;
    let cl = weight / (q * s);
    let cd = polar.cd(cl);
    let drag = q * s * cd;
    Ok(LevelFlight {
        cl,
        cd,
        drag,
        power: drag * v,
        l_d: cl / cd,
    })
}

/// Stall speed `√(2W/(ρ S CL_max))`, m/s.
pub fn stall_speed(weight: f64, s: f64, rho: f64, cl_max: f64) -> Result<f64> {
    positive("weight", weight)?;
    positive("wing area", s)?;
    positive("density", rho)?;
    positive("maximum lift coefficient", cl_max)?;
    Ok((2.0 * weight / (rho * s * cl_max)).sqrt())
}

/// The still-air glide distance from height `h` at the best glide ratio, m.
pub fn glide_range(height: f64, polar: &DragPolar) -> Result<f64> {
    non_negative("height", height)?;
    Ok(height * polar.best_glide()?.l_d_max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} vs {b} (tolerance {tol})");
    }

    #[test]
    fn a_symmetric_airfoil_has_no_zero_lift_angle_or_moment() {
        let a = naca4_thin(0.0, 0.0).unwrap();
        close(a.alpha_l0, 0.0, 1e-15);
        close(a.cm_c4, 0.0, 1e-15);
        close(a.cl(5f64.to_radians()), 2.0 * PI * 5f64.to_radians(), 1e-12);
        close(a.cl(5f64.to_radians()), 0.5483, 1e-4);
        assert!(a.x_cp(0.0).is_none());
    }

    #[test]
    fn the_naca_2412_has_the_thin_airfoil_values_of_the_textbook() {
        // Anderson, Fundamentals of Aerodynamics, example 4.x: α_L0 = -2.07°, cm,c/4 = -0.0529
        // (measured: -2.0° and -0.047).
        let a = naca4_thin(0.02, 0.4).unwrap();
        close(a.alpha_l0.to_degrees(), -2.07, 0.02);
        close(a.cm_c4, -0.0529, 0.001);
        assert!(
            a.cl(0.0) > 0.2,
            "positive camber lifts at zero angle of attack"
        );
        // The centre of pressure sits behind the quarter chord and approaches it as α grows.
        let cp_low = a.x_cp(2f64.to_radians()).unwrap();
        let cp_high = a.x_cp(10f64.to_radians()).unwrap();
        assert!(cp_low > cp_high && cp_high > 0.25);
    }

    #[test]
    fn camber_is_refused_outside_the_family() {
        assert!(naca4_thin(0.5, 0.4).is_err());
        assert!(naca4_thin(0.02, 1.2).is_err());
        assert!(naca4_thin(-0.01, 0.4).is_err());
    }

    #[test]
    fn the_elliptic_wing_has_unit_span_efficiency_and_the_classic_lift_slope() {
        let w = Wing::flat(10.0, Planform::Elliptical { root_chord: 1.5 });
        let alpha = 5f64.to_radians();
        let s = lifting_line(&w, alpha, 40).unwrap();
        close(s.e, 1.0, 1e-6);
        let ar = w.aspect_ratio();
        // CL = a0 α / (1 + a0/(π AR)), CDi = CL²/(π AR).
        close(s.cl, 2.0 * PI * alpha / (1.0 + 2.0 / ar), 1e-6);
        close(s.cdi, s.cl * s.cl / (PI * ar), 1e-8);
        // Elliptic loading and constant section lift along the span.
        for (eta, g) in s.eta.iter().zip(&s.loading) {
            close(*g, (1.0 - eta * eta).sqrt(), 2e-3);
        }
        let mid = s.section_cl[10];
        close(s.section_cl[0], mid, 1e-3);
    }

    #[test]
    fn a_rectangular_wing_is_less_efficient_than_a_tapered_one() {
        let rect = Wing::flat(
            6.0,
            Planform::Tapered {
                root_chord: 1.0,
                tip_chord: 1.0,
            },
        );
        let taper = Wing::flat(
            6.0,
            Planform::Tapered {
                root_chord: 1.43,
                tip_chord: 0.57,
            },
        );
        close(rect.aspect_ratio(), 6.0, 1e-12);
        let a = lifting_line(&rect, 0.05, 50).unwrap();
        let b = lifting_line(&taper, 0.05, 50).unwrap();
        // Glauert: δ ≈ 0.05–0.06 for AR 6 rectangular, ≈ 0.01 at taper ratio 0.4.
        assert!(a.e > 0.90 && a.e < 0.97, "rectangular e = {}", a.e);
        assert!(b.e > 0.985 && b.e <= 1.0 + 1e-9, "tapered e = {}", b.e);
        assert!(b.e > a.e);
        // Converged in the number of terms.
        let coarse = lifting_line(&rect, 0.05, 20).unwrap();
        close(coarse.cl, a.cl, 2e-3);
    }

    #[test]
    fn the_finite_wing_slope_is_below_the_section_slope_and_follows_the_ar() {
        let low = Wing::flat(
            4.0,
            Planform::Tapered {
                root_chord: 1.0,
                tip_chord: 1.0,
            },
        );
        let high = Wing::flat(
            12.0,
            Planform::Tapered {
                root_chord: 1.0,
                tip_chord: 1.0,
            },
        );
        let a_low = wing_lift_slope(&low, 40).unwrap();
        let a_high = wing_lift_slope(&high, 40).unwrap();
        assert!(a_low < a_high && a_high < 2.0 * PI);
        // Prandtl's approximation a0/(1 + a0/(π AR)) is within a few per cent for a rectangle.
        close(a_high, 2.0 * PI / (1.0 + 2.0 / 12.0), 0.35);
    }

    #[test]
    fn washout_unloads_the_tip_and_a_cambered_wing_lifts_at_zero_angle() {
        let mut w = Wing::flat(
            8.0,
            Planform::Tapered {
                root_chord: 1.0,
                tip_chord: 0.6,
            },
        );
        let flat = lifting_line(&w, 0.1, 40).unwrap();
        w.twist_tip = -3f64.to_radians();
        let twisted = lifting_line(&w, 0.1, 40).unwrap();
        assert!(twisted.cl < flat.cl);
        let tip = |s: &LiftingLine| s.loading[s.loading.len() - 2];
        assert!(tip(&twisted) < tip(&flat));
        w.twist_tip = 0.0;
        w.alpha_l0_root = -2f64.to_radians();
        w.alpha_l0_tip = -2f64.to_radians();
        assert!(lifting_line(&w, 0.0, 40).unwrap().cl > 0.1);
    }

    #[test]
    fn the_lifting_line_refuses_nonsense() {
        let w = Wing::flat(-1.0, Planform::Elliptical { root_chord: 1.0 });
        assert!(lifting_line(&w, 0.0, 20).is_err());
        let ok = Wing::flat(5.0, Planform::Elliptical { root_chord: 1.0 });
        assert!(lifting_line(&ok, f64::NAN, 20).is_err());
        assert!(lifting_line(&ok, 0.0, 0).is_err());
    }

    #[test]
    fn the_drag_polar_gives_the_best_glide_and_level_flight_is_consistent() {
        let p = DragPolar {
            cd0: 0.02,
            e: 0.85,
            aspect_ratio: 9.0,
        };
        let g = p.best_glide().unwrap();
        close(g.cd, 0.04, 1e-12);
        close(g.cl, (0.02 * PI * 0.85 * 9.0f64).sqrt(), 1e-12);
        close(g.l_d_max, g.cl / g.cd, 1e-9);
        // At CL for best glide the induced drag equals the parasite drag.
        close(p.k() * g.cl * g.cl, p.cd0, 1e-12);
        // A 1000 kg aeroplane, 16 m² wing, sea level, 50 m/s.
        let weight = 1000.0 * 9.80665;
        let f = level_flight(weight, 16.0, 1.225, 50.0, &p).unwrap();
        close(f.cl, weight / (0.5 * 1.225 * 2500.0 * 16.0), 1e-12);
        close(f.drag * f.l_d, weight, 1e-6);
        close(f.power, f.drag * 50.0, 1e-9);
        close(
            stall_speed(weight, 16.0, 1.225, 1.6).unwrap(),
            (2.0 * weight / (1.225 * 16.0 * 1.6)).sqrt(),
            1e-12,
        );
        close(glide_range(1000.0, &p).unwrap(), 1000.0 * g.l_d_max, 1e-9);
        assert!(level_flight(weight, 16.0, 1.225, 0.0, &p).is_err());
    }
}
