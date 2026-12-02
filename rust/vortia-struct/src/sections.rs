// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross sections and materials: properties from dimensions, and a catalogue of rolled steel
//! sections (published area and second moment of area about the strong axis).

use crate::model::{Material, Section};
use crate::{Result, invalid};

fn check(what: &str, v: f64) -> Result<f64> {
    if v.is_finite() && v > 0.0 {
        Ok(v)
    } else {
        invalid(format!("{what} must be a positive number, got {v}"))
    }
}

/// A solid rectangle `b` wide and `h` deep (m).
pub fn rectangle(name: &str, b: f64, h: f64) -> Result<Section> {
    check("The width", b)?;
    check("The depth", h)?;
    let a = b * h;
    Ok(Section {
        name: name.into(),
        a,
        i: b * h * h * h / 12.0,
        depth: h,
        shear_area: a * 5.0 / 6.0,
        iy: h * b * b * b / 12.0,
        j: rectangle_torsion(b, h),
        width: b,
    })
}

/// The torsion constant of a solid rectangle `b` by `h` (m⁴): the series for the St Venant
/// stress function, summed until its terms vanish.
fn rectangle_torsion(b: f64, h: f64) -> f64 {
    let (long, short) = if h >= b { (h, b) } else { (b, h) };
    let mut series = 0.0;
    for k in (1..200).step_by(2) {
        let n = f64::from(k);
        series += (n * std::f64::consts::PI * long / (2.0 * short)).tanh() / n.powi(5);
    }
    let pi5 = std::f64::consts::PI.powi(5);
    long * short.powi(3) / 3.0 - 64.0 * short.powi(4) / pi5 * series
}

/// A solid circle of diameter `d` (m).
pub fn circle(name: &str, d: f64) -> Result<Section> {
    check("The diameter", d)?;
    let a = std::f64::consts::PI * d * d / 4.0;
    Ok(Section {
        name: name.into(),
        a,
        i: std::f64::consts::PI * d.powi(4) / 64.0,
        depth: d,
        shear_area: 0.9 * a,
        iy: std::f64::consts::PI * d.powi(4) / 64.0,
        j: std::f64::consts::PI * d.powi(4) / 32.0,
        width: d,
    })
}

/// A circular tube of outer diameter `d` and wall `t` (m).
pub fn tube(name: &str, d: f64, t: f64) -> Result<Section> {
    check("The diameter", d)?;
    check("The wall thickness", t)?;
    if 2.0 * t >= d {
        return invalid("The wall of a tube must be thinner than its radius");
    }
    let di = d - 2.0 * t;
    let a = std::f64::consts::PI / 4.0 * (d * d - di * di);
    Ok(Section {
        name: name.into(),
        a,
        i: std::f64::consts::PI / 64.0 * (d.powi(4) - di.powi(4)),
        depth: d,
        shear_area: a / 2.0,
        iy: std::f64::consts::PI / 64.0 * (d.powi(4) - di.powi(4)),
        j: std::f64::consts::PI / 32.0 * (d.powi(4) - di.powi(4)),
        width: d,
    })
}

/// A rectangular hollow section `b` wide, `h` deep, with a wall `t` (m).
pub fn box_section(name: &str, b: f64, h: f64, t: f64) -> Result<Section> {
    check("The width", b)?;
    check("The depth", h)?;
    check("The wall thickness", t)?;
    if 2.0 * t >= b.min(h) {
        return invalid("The wall of a box section must be thinner than half its width and depth");
    }
    let (bi, hi) = (b - 2.0 * t, h - 2.0 * t);
    Ok(Section {
        name: name.into(),
        a: b * h - bi * hi,
        i: (b * h.powi(3) - bi * hi.powi(3)) / 12.0,
        depth: h,
        shear_area: 2.0 * hi * t,
        iy: (h * b.powi(3) - hi * bi.powi(3)) / 12.0,
        j: 2.0 * (b - t).powi(2) * (h - t).powi(2) * t / (b + h - 2.0 * t),
        width: b,
    })
}

/// An I section from its dimensions (m): depth `h`, flange width `b`, web `tw`, flange `tf`
/// and root radius `r`.
pub fn i_section(name: &str, h: f64, b: f64, tw: f64, tf: f64, r: f64) -> Result<Section> {
    check("The depth", h)?;
    check("The flange width", b)?;
    check("The web thickness", tw)?;
    check("The flange thickness", tf)?;
    if !(r.is_finite() && r >= 0.0) {
        return invalid("The root radius must not be negative");
    }
    if 2.0 * tf >= h || tw >= b {
        return invalid("The flanges and web of an I section do not fit its depth and width");
    }
    let hw = h - 2.0 * tf;
    let fillet = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let y = hw / 2.0 - 0.2234 * r;
    let a = 2.0 * b * tf + hw * tw + 4.0 * fillet;
    let i = b * h.powi(3) / 12.0 - (b - tw) * hw.powi(3) / 12.0
        + 4.0 * (fillet * y * y + 0.0075 * r.powi(4));
    Ok(Section {
        name: name.into(),
        a,
        i,
        depth: h,
        shear_area: h * tw,
        iy: (2.0 * tf * b.powi(3) + hw * tw.powi(3)) / 12.0
            + 4.0 * fillet * (tw / 2.0 + 0.2234 * r).powi(2),
        j: (2.0 * b * tf.powi(3) + hw * tw.powi(3)) / 3.0,
        width: b,
    })
}

/// A rolled section: its geometry (mm) and the published area (cm²) and strong-axis second
/// moment of area (cm⁴).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rolled {
    /// Its designation.
    pub name: &'static str,
    /// Depth (mm).
    pub h: f64,
    /// Flange width (mm).
    pub b: f64,
    /// Web thickness (mm).
    pub tw: f64,
    /// Flange thickness (mm).
    pub tf: f64,
    /// Root radius (mm).
    pub r: f64,
    /// Published area (cm²).
    pub a: f64,
    /// Published strong-axis second moment of area (cm⁴).
    pub i: f64,
}

macro_rules! rolled {
    ($($n:literal $h:literal $b:literal $tw:literal $tf:literal $r:literal $a:literal $i:literal;)*) => {
        &[$(Rolled { name: $n, h: $h, b: $b, tw: $tw, tf: $tf, r: $r, a: $a, i: $i }),*]
    };
}

/// The catalogue: IPE, HEA and HEB sections.
pub const ROLLED: &[Rolled] = rolled![
    "IPE100" 100.0 55.0 4.1 5.7 7.0 10.3 171.0;
    "IPE120" 120.0 64.0 4.4 6.3 7.0 13.2 318.0;
    "IPE140" 140.0 73.0 4.7 6.9 7.0 16.4 541.0;
    "IPE160" 160.0 82.0 5.0 7.4 9.0 20.1 869.0;
    "IPE180" 180.0 91.0 5.3 8.0 9.0 23.9 1317.0;
    "IPE200" 200.0 100.0 5.6 8.5 12.0 28.5 1943.0;
    "IPE220" 220.0 110.0 5.9 9.2 12.0 33.4 2772.0;
    "IPE240" 240.0 120.0 6.2 9.8 15.0 39.1 3892.0;
    "IPE270" 270.0 135.0 6.6 10.2 15.0 45.9 5790.0;
    "IPE300" 300.0 150.0 7.1 10.7 15.0 53.8 8356.0;
    "IPE330" 330.0 160.0 7.5 11.5 18.0 62.6 11770.0;
    "IPE360" 360.0 170.0 8.0 12.7 18.0 72.7 16270.0;
    "IPE400" 400.0 180.0 8.6 13.5 21.0 84.5 23130.0;
    "IPE450" 450.0 190.0 9.4 14.6 21.0 98.8 33740.0;
    "IPE500" 500.0 200.0 10.2 16.0 21.0 115.5 48200.0;
    "IPE550" 550.0 210.0 11.1 17.2 24.0 134.4 67120.0;
    "IPE600" 600.0 220.0 12.0 19.0 24.0 156.0 92080.0;
    "HEA100" 96.0 100.0 5.0 8.0 12.0 21.2 349.0;
    "HEA120" 114.0 120.0 5.0 8.0 12.0 25.3 606.0;
    "HEA140" 133.0 140.0 5.5 8.5 12.0 31.4 1033.0;
    "HEA160" 152.0 160.0 6.0 9.0 15.0 38.8 1673.0;
    "HEA180" 171.0 180.0 6.0 9.5 15.0 45.3 2510.0;
    "HEA200" 190.0 200.0 6.5 10.0 18.0 53.8 3692.0;
    "HEA220" 210.0 220.0 7.0 11.0 18.0 64.3 5410.0;
    "HEA240" 230.0 240.0 7.5 12.0 21.0 76.8 7763.0;
    "HEA260" 250.0 260.0 7.5 12.5 24.0 86.8 10450.0;
    "HEA280" 270.0 280.0 8.0 13.0 24.0 97.3 13670.0;
    "HEA300" 290.0 300.0 8.5 14.0 27.0 112.5 18260.0;
    "HEB100" 100.0 100.0 6.0 10.0 12.0 26.0 450.0;
    "HEB120" 120.0 120.0 6.5 11.0 12.0 34.0 864.0;
    "HEB140" 140.0 140.0 7.0 12.0 12.0 43.0 1509.0;
    "HEB160" 160.0 160.0 8.0 13.0 15.0 54.3 2492.0;
    "HEB180" 180.0 180.0 8.5 14.0 15.0 65.3 3831.0;
    "HEB200" 200.0 200.0 9.0 15.0 18.0 78.1 5696.0;
    "HEB220" 220.0 220.0 9.5 16.0 18.0 91.0 8091.0;
    "HEB240" 240.0 240.0 10.0 17.0 21.0 106.0 11260.0;
    "HEB260" 260.0 260.0 10.0 17.5 24.0 118.4 14920.0;
    "HEB280" 280.0 280.0 10.5 18.0 24.0 131.4 19270.0;
    "HEB300" 300.0 300.0 11.0 19.0 27.0 149.1 25170.0;
];

/// A rolled section by designation (`IPE200`, `hea 200`, `HEB-300`…), as a [`Section`].
pub fn rolled(designation: &str) -> Option<Section> {
    let key: String = designation
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    let r = ROLLED.iter().find(|r| r.name == key)?;
    // The weak-axis moment and the torsion constant come from the geometry: the catalogue
    // publishes only the strong-axis values.
    let (h, b, tw, tf) = (r.h * 1e-3, r.b * 1e-3, r.tw * 1e-3, r.tf * 1e-3);
    let geometry = i_section(r.name, h, b, tw, tf, r.r * 1e-3).ok();
    Some(Section {
        name: r.name.into(),
        a: r.a * 1e-4,
        i: r.i * 1e-8,
        depth: h,
        shear_area: h * tw,
        iy: geometry.as_ref().map_or(0.0, |g| g.iy),
        j: geometry.as_ref().map_or(0.0, |g| g.j),
        width: b,
    })
}

/// A few common materials: structural steels, aluminium, concrete and timber.
pub fn materials() -> Vec<Material> {
    let m = |name: &str, e_gpa: f64, fy_mpa: f64, density: f64| Material {
        name: name.into(),
        e: e_gpa * 1e9,
        fy: fy_mpa * 1e6,
        density,
        nu: if e_gpa > 100.0 { 0.3 } else { 0.25 },
    };
    vec![
        m("S235", 210.0, 235.0, 7850.0),
        m("S275", 210.0, 275.0, 7850.0),
        m("S355", 210.0, 355.0, 7850.0),
        m("Aluminium 6061-T6", 69.0, 240.0, 2700.0),
        m("Concrete C30/37", 33.0, 0.0, 2500.0),
        m("Timber C24", 11.0, 24.0, 420.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_sections_match_their_formulas() {
        let r = rectangle("r", 0.2, 0.4).unwrap();
        assert!((r.a - 0.08).abs() < 1e-15);
        assert!((r.i - 0.2 * 0.4_f64.powi(3) / 12.0).abs() < 1e-15);
        let c = circle("c", 0.1).unwrap();
        assert!((c.i - std::f64::consts::PI * 1e-4 / 64.0).abs() < 1e-15);
        let t = tube("t", 0.1, 0.005).unwrap();
        let exact = std::f64::consts::PI / 64.0 * (0.1_f64.powi(4) - 0.09_f64.powi(4));
        assert!((t.i - exact).abs() < 1e-15);
        let b = box_section("b", 0.1, 0.2, 0.01).unwrap();
        assert!((b.a - (0.02 - 0.08 * 0.18)).abs() < 1e-15);
    }

    #[test]
    fn bad_dimensions_are_refused_with_the_reason() {
        assert!(rectangle("r", 0.0, 0.1).is_err());
        assert!(circle("c", f64::NAN).is_err());
        assert!(tube("t", 0.1, 0.06).is_err());
        assert!(i_section("i", 0.1, 0.05, 0.06, 0.01, 0.0).is_err());
    }

    #[test]
    fn the_geometry_of_every_rolled_section_reproduces_its_published_values() {
        for r in ROLLED {
            let s = i_section(
                r.name,
                r.h * 1e-3,
                r.b * 1e-3,
                r.tw * 1e-3,
                r.tf * 1e-3,
                r.r * 1e-3,
            )
            .unwrap();
            let (a, i) = (s.a * 1e4, s.i * 1e8);
            assert!(
                (a / r.a - 1.0).abs() < 0.025,
                "{}: area {a} against {}",
                r.name,
                r.a
            );
            assert!(
                (i / r.i - 1.0).abs() < 0.025,
                "{}: I {i} against {}",
                r.name,
                r.i
            );
        }
    }

    #[test]
    fn a_designation_is_found_however_it_is_written() {
        let a = rolled("ipe 200").unwrap();
        assert_eq!(a.name, "IPE200");
        assert!((a.i - 1943e-8).abs() < 1e-12);
        assert!(rolled("HEB-300").is_some());
        assert!(rolled("W12x26").is_none());
    }
}
