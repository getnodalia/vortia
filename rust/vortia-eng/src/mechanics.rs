// SPDX-License-Identifier: GPL-3.0-or-later
//! Strength of materials: closed-form beams, buckling, stress states, sections, shafts,
//! pressure vessels, thermal strain and springs. Everything is SI (m, N, Pa); the catalogue
//! converts the units people type.

use crate::{Result, domain, non_negative, positive};
use std::f64::consts::PI;

/// Reactions, peak bending moment and deflection of a simply supported beam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimpleBeam {
    /// Reaction at the left support (N).
    pub ra: f64,
    /// Reaction at the right support (N).
    pub rb: f64,
    /// Largest sagging moment (N·m).
    pub m_max: f64,
    /// Where it is, from the left support (m).
    pub m_at: f64,
    /// Largest deflection, downwards (m).
    pub defl_max: f64,
    /// Where it is (m).
    pub defl_at: f64,
}

/// A simply supported beam of span `l` with a uniform load `w` (N/m) over all of it and a
/// point load `p` (N) at `a` from the left support, both downwards; `ei` is the bending
/// stiffness (N·m²).
pub fn simple_beam(l: f64, w: f64, p: f64, a: f64, ei: f64) -> Result<SimpleBeam> {
    positive("The span", l)?;
    positive("The bending stiffness", ei)?;
    non_negative("The uniform load", w)?;
    non_negative("The point load", p)?;
    if !(a >= 0.0 && a <= l) {
        return domain(format!(
            "The point load must act on the span (0 to {l} m), got {a} m"
        ));
    }
    let b = l - a;
    let ra = w * l / 2.0 + p * b / l;
    let rb = w * l / 2.0 + p * a / l;
    let steps = 2000_usize;
    let (mut m_max, mut m_at, mut d_max, mut d_at) = (f64::MIN, 0.0, 0.0_f64, 0.0);
    for i in 0..=steps {
        let x = l * i as f64 / steps as f64;
        let m = ra * x - w * x * x / 2.0 - if x > a { p * (x - a) } else { 0.0 };
        if m > m_max {
            m_max = m;
            m_at = x;
        }
        let udl = w * x * (l.powi(3) - 2.0 * l * x * x + x.powi(3)) / (24.0 * ei);
        let point = if x <= a {
            p * b * x * (l * l - b * b - x * x) / (6.0 * l * ei)
        } else {
            p * a * (l - x) * (2.0 * l * x - x * x - a * a) / (6.0 * l * ei)
        };
        if udl + point > d_max {
            d_max = udl + point;
            d_at = x;
        }
    }
    Ok(SimpleBeam {
        ra,
        rb,
        m_max,
        m_at,
        defl_max: d_max,
        defl_at: d_at,
    })
}

/// A cantilever's fixed-end reaction and moment and its tip deflection and slope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cantilever {
    /// Reaction (N).
    pub shear: f64,
    /// Fixed-end moment (N·m).
    pub moment: f64,
    /// Tip deflection (m).
    pub tip_deflection: f64,
    /// Tip rotation (rad).
    pub tip_slope: f64,
}

/// A cantilever of length `l` with a uniform load `w` (N/m) and a tip load `p` (N), downwards.
pub fn cantilever(l: f64, w: f64, p: f64, ei: f64) -> Result<Cantilever> {
    positive("The length", l)?;
    positive("The bending stiffness", ei)?;
    non_negative("The uniform load", w)?;
    non_negative("The tip load", p)?;
    Ok(Cantilever {
        shear: w * l + p,
        moment: w * l * l / 2.0 + p * l,
        tip_deflection: p * l.powi(3) / (3.0 * ei) + w * l.powi(4) / (8.0 * ei),
        tip_slope: p * l * l / (2.0 * ei) + w * l.powi(3) / (6.0 * ei),
    })
}

/// Euler's critical load for a column of effective length `k * l`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Buckling {
    /// Critical load (N).
    pub load: f64,
    /// Critical stress (Pa).
    pub stress: f64,
    /// Radius of gyration (m).
    pub radius: f64,
    /// Slenderness `k l / r`.
    pub slenderness: f64,
}

/// Euler buckling of a column: length `l`, effective-length factor `k` (1 pinned–pinned,
/// 0.5 fixed–fixed, 0.7 fixed–pinned, 2 cantilever), modulus `e`, second moment `i`, area `a`.
pub fn euler_buckling(l: f64, k: f64, e: f64, i: f64, a: f64) -> Result<Buckling> {
    positive("The length", l)?;
    positive("The effective-length factor", k)?;
    positive("The modulus", e)?;
    positive("The second moment of area", i)?;
    positive("The area", a)?;
    let le = k * l;
    let load = PI * PI * e * i / (le * le);
    let radius = (i / a).sqrt();
    Ok(Buckling {
        load,
        stress: load / a,
        radius,
        slenderness: le / radius,
    })
}

/// The principal stresses and shear of a plane stress state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mohr {
    /// Larger principal stress.
    pub s1: f64,
    /// Smaller principal stress.
    pub s2: f64,
    /// Largest in-plane shear.
    pub tau_max: f64,
    /// Angle from x to the larger principal direction (radians).
    pub theta: f64,
    /// Von Mises equivalent stress (plane stress).
    pub von_mises: f64,
    /// Tresca equivalent stress (twice the largest shear, with the zero out-of-plane stress).
    pub tresca: f64,
}

/// Mohr's circle for `sx`, `sy` and `txy`.
pub fn mohr(sx: f64, sy: f64, txy: f64) -> Result<Mohr> {
    for (n, v) in [("sx", sx), ("sy", sy), ("txy", txy)] {
        if !v.is_finite() {
            return domain(format!("{n} must be a finite number"));
        }
    }
    let c = (sx + sy) / 2.0;
    let r = (((sx - sy) / 2.0).powi(2) + txy * txy).sqrt();
    let (s1, s2) = (c + r, c - r);
    Ok(Mohr {
        s1,
        s2,
        tau_max: r,
        theta: 0.5 * (2.0 * txy).atan2(sx - sy),
        von_mises: (s1 * s1 - s1 * s2 + s2 * s2).sqrt(),
        tresca: s1.abs().max(s2.abs()).max((s1 - s2).abs()),
    })
}

/// Area, second moments, section moduli and radii of a solid rectangle `b × h`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectSection {
    /// Area.
    pub a: f64,
    /// Second moment about the horizontal axis (strong).
    pub iy: f64,
    /// Second moment about the vertical axis.
    pub iz: f64,
    /// Elastic section modulus about the horizontal axis.
    pub wy: f64,
    /// Plastic section modulus about the horizontal axis.
    pub wpl: f64,
    /// Radius of gyration about the horizontal axis.
    pub ry: f64,
}

/// A solid rectangle.
pub fn rect_section(b: f64, h: f64) -> Result<RectSection> {
    positive("The width", b)?;
    positive("The depth", h)?;
    let a = b * h;
    let iy = b * h.powi(3) / 12.0;
    Ok(RectSection {
        a,
        iy,
        iz: h * b.powi(3) / 12.0,
        wy: iy / (h / 2.0),
        wpl: b * h * h / 4.0,
        ry: (iy / a).sqrt(),
    })
}

/// An I or H section (no root radii) of depth `h`, flange width `b`, web `tw`, flange `tf`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ISection {
    /// Area.
    pub a: f64,
    /// Strong-axis second moment.
    pub iy: f64,
    /// Weak-axis second moment.
    pub iz: f64,
    /// Strong-axis elastic modulus.
    pub wy: f64,
    /// Strong-axis plastic modulus.
    pub wpl: f64,
    /// Strong-axis radius of gyration.
    pub ry: f64,
    /// Web shear area `h·tw`.
    pub av: f64,
}

/// An I section.
pub fn i_section(h: f64, b: f64, tw: f64, tf: f64) -> Result<ISection> {
    positive("The depth", h)?;
    positive("The flange width", b)?;
    positive("The web thickness", tw)?;
    positive("The flange thickness", tf)?;
    if 2.0 * tf >= h || tw >= b {
        return domain(
            "The flanges must leave room for the web (2·tf < h) and the web must be thinner than the flange is wide",
        );
    }
    let hw = h - 2.0 * tf;
    let a = 2.0 * b * tf + hw * tw;
    let iy = (b * h.powi(3) - (b - tw) * hw.powi(3)) / 12.0;
    let iz = (2.0 * tf * b.powi(3) + hw * tw.powi(3)) / 12.0;
    Ok(ISection {
        a,
        iy,
        iz,
        wy: iy / (h / 2.0),
        wpl: b * tf * (h - tf) + tw * hw * hw / 4.0,
        ry: (iy / a).sqrt(),
        av: h * tw,
    })
}

/// A shaft in torsion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shaft {
    /// Torque `P/ω` (N·m).
    pub torque: f64,
    /// Polar second moment (m⁴).
    pub j: f64,
    /// Largest shear stress at the surface (Pa).
    pub tau: f64,
    /// Angle of twist over the length (radians).
    pub twist: f64,
}

/// A shaft of outer diameter `d` and bore `di` (0 for solid), length `l`, shear modulus `g`,
/// carrying `power` (W) at `rpm`.
pub fn shaft(power: f64, rpm: f64, d: f64, di: f64, l: f64, g: f64) -> Result<Shaft> {
    positive("The power", power)?;
    positive("The speed", rpm)?;
    positive("The diameter", d)?;
    non_negative("The bore", di)?;
    positive("The length", l)?;
    positive("The shear modulus", g)?;
    if di >= d {
        return domain("The bore must be smaller than the outer diameter");
    }
    let torque = power / (rpm * 2.0 * PI / 60.0);
    let j = PI * (d.powi(4) - di.powi(4)) / 32.0;
    Ok(Shaft {
        torque,
        j,
        tau: torque * d / 2.0 / j,
        twist: torque * l / (g * j),
    })
}

/// Membrane stresses of a thin-walled pressure vessel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vessel {
    /// Hoop stress of a cylinder `pD/2t`.
    pub hoop: f64,
    /// Longitudinal stress of a cylinder `pD/4t`.
    pub axial: f64,
    /// Stress in a sphere of the same size `pD/4t`.
    pub sphere: f64,
    /// Von Mises stress of the cylinder wall.
    pub von_mises: f64,
}

/// A vessel of mean diameter `d`, wall `t`, gauge pressure `p`.
pub fn vessel(p: f64, d: f64, t: f64) -> Result<Vessel> {
    non_negative("The pressure", p)?;
    positive("The diameter", d)?;
    positive("The wall thickness", t)?;
    if 2.0 * t >= d {
        return domain("The wall must be thinner than the radius");
    }
    let hoop = p * d / (2.0 * t);
    let axial = p * d / (4.0 * t);
    Ok(Vessel {
        hoop,
        axial,
        sphere: axial,
        von_mises: (hoop * hoop - hoop * axial + axial * axial).sqrt(),
    })
}

/// Combined axial force, bending and shear at a section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Combined {
    /// Normal stress at the top fibre (tension positive, sagging moment compresses the top).
    pub top: f64,
    /// Normal stress at the bottom fibre.
    pub bottom: f64,
    /// Average shear stress `V/Av`.
    pub shear: f64,
}

/// The properties of a cross-section that the stresses of [`combined`] need.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cross {
    /// Area, m².
    pub area: f64,
    /// Second moment of area about the bending axis, m⁴.
    pub inertia: f64,
    /// Distance from the axis to the top fibre, m.
    pub c_top: f64,
    /// Distance from the axis to the bottom fibre, m.
    pub c_bottom: f64,
    /// Shear area, m².
    pub shear_area: f64,
}

/// Stresses from an axial force `n` (tension +), a sagging moment `m` and a shear `v`.
pub fn combined(n: f64, m: f64, v: f64, cross: Cross) -> Result<Combined> {
    let Cross {
        area: a,
        inertia: i,
        c_top,
        c_bottom,
        shear_area: av,
    } = cross;
    positive("The area", a)?;
    positive("The second moment of area", i)?;
    positive("The distance to the top fibre", c_top)?;
    positive("The distance to the bottom fibre", c_bottom)?;
    positive("The shear area", av)?;
    for (name, x) in [
        ("The axial force", n),
        ("The moment", m),
        ("The shear force", v),
    ] {
        if !x.is_finite() {
            return domain(format!("{name} must be a finite number"));
        }
    }
    Ok(Combined {
        top: n / a - m * c_top / i,
        bottom: n / a + m * c_bottom / i,
        shear: v / av,
    })
}

/// Free expansion and restrained thermal stress of a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thermal {
    /// Free change of length (m).
    pub expansion: f64,
    /// Thermal strain.
    pub strain: f64,
    /// Stress if both ends are held (compressive for a rise): `E α ΔT`, positive here.
    pub restrained: f64,
}

/// A bar of length `l`, modulus `e`, expansion coefficient `alpha` (1/K), temperature change `dt`.
pub fn thermal(l: f64, e: f64, alpha: f64, dt: f64) -> Result<Thermal> {
    positive("The length", l)?;
    positive("The modulus", e)?;
    positive("The expansion coefficient", alpha)?;
    if !dt.is_finite() {
        return domain("The temperature change must be a finite number");
    }
    let strain = alpha * dt;
    Ok(Thermal {
        expansion: strain * l,
        strain,
        restrained: e * strain.abs(),
    })
}

/// A helical compression spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    /// Stiffness `G d⁴ / 8 D³ n` (N/m).
    pub rate: f64,
    /// Spring index `D/d`.
    pub index: f64,
    /// Wahl correction factor.
    pub wahl: f64,
    /// Deflection under the load (m).
    pub deflection: f64,
    /// Corrected shear stress in the wire (Pa).
    pub stress: f64,
}

/// A spring of wire diameter `d`, mean coil diameter `dm`, `n` active coils, shear modulus
/// `g`, loaded with `f`.
pub fn spring(g: f64, d: f64, dm: f64, n: f64, f: f64) -> Result<Spring> {
    positive("The shear modulus", g)?;
    positive("The wire diameter", d)?;
    positive("The mean coil diameter", dm)?;
    positive("The number of active coils", n)?;
    non_negative("The load", f)?;
    let c = dm / d;
    if c <= 1.0 {
        return domain("The mean coil diameter must be larger than the wire diameter");
    }
    let rate = g * d.powi(4) / (8.0 * dm.powi(3) * n);
    let wahl = (4.0 * c - 1.0) / (4.0 * c - 4.0) + 0.615 / c;
    Ok(Spring {
        rate,
        index: c,
        wahl,
        deflection: f / rate,
        stress: wahl * 8.0 * f * dm / (PI * d.powi(3)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, rel: f64, what: &str) {
        assert!(
            (a - b).abs() <= rel * b.abs().max(1e-12),
            "{what}: {a} vs {b}"
        );
    }

    const EI: f64 = 210e9 * 8356e-8;

    #[test]
    fn a_simply_supported_beam_matches_the_textbook() {
        let b = simple_beam(6.0, 20e3, 0.0, 3.0, EI).unwrap();
        close(b.ra, 60e3, 1e-12, "reaction");
        close(b.m_max, 90e3, 1e-6, "wL²/8");
        close(
            b.defl_max,
            5.0 * 20e3 * 6.0_f64.powi(4) / (384.0 * EI),
            1e-5,
            "5wL⁴/384EI",
        );
        // A midspan point load: PL/4 and PL³/48EI.
        let p = simple_beam(6.0, 0.0, 30e3, 3.0, EI).unwrap();
        close(p.m_max, 30e3 * 6.0 / 4.0, 1e-6, "PL/4");
        close(p.defl_max, 30e3 * 216.0 / (48.0 * EI), 1e-5, "PL³/48EI");
        // An off-centre load puts the larger reaction at the nearer support.
        let q = simple_beam(6.0, 0.0, 30e3, 1.0, EI).unwrap();
        close(q.ra, 25e3, 1e-12, "Pb/L");
        close(q.rb, 5e3, 1e-12, "Pa/L");
    }

    #[test]
    fn a_cantilever_matches_the_textbook() {
        let c = cantilever(2.0, 0.0, 10e3, EI).unwrap();
        close(c.tip_deflection, 10e3 * 8.0 / (3.0 * EI), 1e-12, "PL³/3EI");
        close(c.tip_slope, 10e3 * 4.0 / (2.0 * EI), 1e-12, "PL²/2EI");
        let u = cantilever(2.0, 5e3, 0.0, EI).unwrap();
        close(u.moment, 5e3 * 4.0 / 2.0, 1e-12, "wL²/2");
        close(u.tip_deflection, 5e3 * 16.0 / (8.0 * EI), 1e-12, "wL⁴/8EI");
    }

    #[test]
    fn euler_buckling_scales_with_the_end_conditions() {
        let pinned = euler_buckling(5.0, 1.0, 210e9, 8356e-8, 53.8e-4).unwrap();
        close(pinned.load, PI * PI * EI / 25.0, 1e-12, "π²EI/L²");
        let fixed = euler_buckling(5.0, 0.5, 210e9, 8356e-8, 53.8e-4).unwrap();
        close(
            fixed.load / pinned.load,
            4.0,
            1e-12,
            "fixed–fixed carries four times",
        );
        close(
            pinned.slenderness,
            5.0 / pinned.radius,
            1e-12,
            "slenderness",
        );
    }

    #[test]
    fn mohr_gives_the_circle_of_the_textbook() {
        let m = mohr(80e6, -40e6, 30e6).unwrap();
        close(
            m.s1,
            20e6 + (60e6_f64.powi(2) + 30e6_f64.powi(2)).sqrt(),
            1e-12,
            "σ1",
        );
        close(m.s1 + m.s2, 40e6, 1e-12, "the trace is invariant");
        close(
            m.tau_max,
            (60e6_f64.powi(2) + 30e6_f64.powi(2)).sqrt(),
            1e-12,
            "τmax",
        );
        // Pure shear: ±τ principal, von Mises √3 τ.
        let s = mohr(0.0, 0.0, 10e6).unwrap();
        close(s.s1, 10e6, 1e-12, "σ1 = τ");
        close(s.von_mises, 3.0_f64.sqrt() * 10e6, 1e-12, "√3 τ");
        close(s.theta, PI / 4.0, 1e-12, "45°");
    }

    #[test]
    fn sections_match_the_published_ones() {
        let r = rect_section(0.2, 0.4).unwrap();
        close(r.iy, 0.2 * 0.4_f64.powi(3) / 12.0, 1e-12, "bh³/12");
        close(
            r.wpl,
            1.5 * r.wy,
            1e-12,
            "the shape factor of a rectangle is 1.5",
        );
        // IPE 300 (h 300, b 150, tw 7.1, tf 10.7): catalogue Iy 8356 cm⁴, A 53.8 cm², Wpl 628 cm³.
        // The root radii are left out, so the figures read about 4 % low; 5 % bounds that.
        let i = i_section(0.3, 0.15, 0.0071, 0.0107).unwrap();
        close(i.iy, 8356e-8, 0.05, "Iy of IPE 300");
        close(i.a, 53.8e-4, 0.05, "A of IPE 300");
        close(i.wpl, 628e-6, 0.05, "Wpl of IPE 300");
    }

    #[test]
    fn a_shaft_turns_power_into_torque() {
        let s = shaft(100e3, 1500.0, 0.06, 0.0, 1.0, 80e9).unwrap();
        close(s.torque, 100e3 / (1500.0 * 2.0 * PI / 60.0), 1e-12, "P/ω");
        close(
            s.tau,
            16.0 * s.torque / (PI * 0.06_f64.powi(3)),
            1e-12,
            "16T/πd³",
        );
        close(s.twist, s.torque * 1.0 / (80e9 * s.j), 1e-12, "TL/GJ");
        assert!(shaft(1.0, 1.0, 0.05, 0.05, 1.0, 80e9).is_err());
    }

    #[test]
    fn a_thin_vessel_has_twice_the_hoop_stress() {
        let v = vessel(1e6, 1.0, 0.01).unwrap();
        close(v.hoop, 50e6, 1e-12, "pD/2t");
        close(v.axial, 25e6, 1e-12, "pD/4t");
        close(
            v.von_mises,
            (50e6_f64.powi(2) - 50e6 * 25e6 + 25e6_f64.powi(2)).sqrt(),
            1e-12,
            "von Mises",
        );
    }

    #[test]
    fn combined_stresses_superpose() {
        let c = combined(
            100e3,
            50e3,
            20e3,
            Cross {
                area: 0.005,
                inertia: 8e-5,
                c_top: 0.15,
                c_bottom: 0.15,
                shear_area: 0.002,
            },
        )
        .unwrap();
        close(c.top, 20e6 - 50e3 * 0.15 / 8e-5, 1e-12, "top");
        close(c.bottom, 20e6 + 50e3 * 0.15 / 8e-5, 1e-12, "bottom");
        close(c.shear, 10e6, 1e-12, "V/Av");
    }

    #[test]
    fn a_held_bar_carries_e_alpha_dt() {
        let t = thermal(2.0, 210e9, 12e-6, 50.0).unwrap();
        close(t.expansion, 2.0 * 12e-6 * 50.0, 1e-12, "αLΔT");
        close(t.restrained, 210e9 * 12e-6 * 50.0, 1e-12, "EαΔT");
    }

    #[test]
    fn a_spring_follows_wahl() {
        let s = spring(79.3e9, 0.004, 0.032, 8.0, 100.0).unwrap();
        close(s.index, 8.0, 1e-12, "C");
        close(s.wahl, 31.0 / 28.0 + 0.615 / 8.0, 1e-12, "Kw");
        close(
            s.rate,
            79.3e9 * 0.004_f64.powi(4) / (8.0 * 0.032_f64.powi(3) * 8.0),
            1e-12,
            "k",
        );
        close(s.deflection * s.rate, 100.0, 1e-12, "F = kδ");
        assert!(spring(79.3e9, 0.004, 0.003, 8.0, 100.0).is_err());
    }

    #[test]
    fn hostile_numbers_are_refused() {
        assert!(simple_beam(f64::NAN, 1.0, 1.0, 0.5, 1.0).is_err());
        assert!(simple_beam(1.0, 1.0, 1.0, 2.0, 1.0).is_err());
        assert!(cantilever(-1.0, 1.0, 1.0, 1.0).is_err());
        assert!(euler_buckling(0.0, 1.0, 1.0, 1.0, 1.0).is_err());
        assert!(mohr(f64::INFINITY, 0.0, 0.0).is_err());
        assert!(i_section(0.1, 0.1, 0.01, 0.06).is_err());
        assert!(vessel(1.0, 1.0, 0.6).is_err());
        assert!(thermal(1.0, 1.0, 1.0, f64::NAN).is_err());
    }
}
