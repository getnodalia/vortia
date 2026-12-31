// SPDX-License-Identifier: MIT OR Apache-2.0
//! What measurements of banks of round tubes in cross flow give: heat transfer and pressure drop.

use std::f64::consts::PI;

/// The heat transfer and the pressure drop of each row far from the first ones. The Reynolds
/// numbers and the pressure coefficient go by the mean speed where the tubes leave the least room,
/// and all lengths by their diameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TubeBankReference {
    /// Žukauskas's (1972) Nusselt number, without its correction for a wall much hotter than the
    /// fluid; none outside `0.7 <= Pr <= 500` and `10 <= Re <= 2e6`.
    pub zukauskas: Option<f64>,
    /// That of ESDU 73031, in the same way.
    pub esdu: Option<f64>,
    /// Gaddis and Gnielinski's (1983) pressure drop per row over `rho U^2/2`; none outside
    /// `1 <= Re <= 3e5`.
    pub pressure: Option<f64>,
}

/// The correlations for a bank with the pitches `transverse` and `longitudinal`, in diameters.
/// They are fits to measurements that scatter by some 15 to 25 %.
///
/// Žukauskas's constants are those in Bejan's *Convection Heat Transfer*, ESDU's those in Hewitt's
/// *Process Heat Transfer*, and the pressure drop is that of the *VDI Heat Atlas*, L1.4.
#[must_use]
pub fn tube_bank(
    re: f64,
    pr: f64,
    (transverse, longitudinal): (f64, f64),
    staggered: bool,
) -> TubeBankReference {
    let (a, b) = (transverse, longitudinal);
    if !(re.is_finite() && re > 0.0 && a > 1.0 && b > 1.0 && a.is_finite() && b.is_finite()) {
        return TubeBankReference {
            zukauskas: None,
            esdu: None,
            pressure: None,
        };
    }
    let heat = (0.7..=500.0).contains(&pr) && (10.0..=2.0e6).contains(&re);
    let (c, m) = match (staggered, re) {
        (true, ..500.0) => (1.04, 0.4),
        (true, ..1.0e3) => (0.71, 0.5),
        (true, ..2.0e5) => (0.35 * (a / b).powf(0.2), 0.6),
        (true, _) => (0.031 * (a / b).powf(0.2), 0.8),
        (false, ..100.0) => (0.9, 0.4),
        (false, ..1.0e3) => (0.52, 0.5),
        (false, ..2.0e5) => (0.27, 0.63),
        (false, _) => (0.033, 0.8),
    };
    let zukauskas = heat.then(|| c * re.powf(m) * pr.powf(0.36));
    let (c, m) = match (staggered, re) {
        (true, ..=300.0) => (1.309, 0.360),
        (true, ..=2.0e5) => (0.273, 0.635),
        (true, _) => (0.124, 0.700),
        (false, ..=300.0) => (0.742, 0.431),
        (false, ..=2.0e5) => (0.211, 0.651),
        (false, _) => (0.116, 0.700),
    };
    let esdu = heat.then(|| c * re.powf(m) * pr.powf(0.34));

    // Where the least room is between a tube and the next row's, the diagonal pitch counts.
    let narrow = staggered && b < 0.5 * (2.0 * a + 1.0).sqrt();
    let across = if narrow { b.hypot(0.5 * a) } else { a };
    let laminar = 280.0 * PI * ((b.sqrt() - 0.6).powi(2) + 0.75)
        / ((4.0 * a * b - PI) * across.powf(1.6) * re);
    let turbulent = if staggered {
        let f = 2.5 + 1.2 / (a - 0.85).powf(1.08) + 0.4 * (b / a - 1.0).powi(3)
            - 0.01 * (a / b - 1.0).powi(3);
        f / re.powf(0.25) * (1.0 - (-(re + 200.0) / 1000.0).exp())
    } else {
        let f = (0.22 + 1.2 * (1.0 - 0.94 / b).powf(0.6) / (a - 0.85).powf(1.3))
            * 10.0_f64.powf(0.47 * (b / a - 1.5))
            + 0.03 * (a - 1.0) * (b - 1.0);
        f / re.powf(0.1 * b / a) * (1.0 - (-(re + 1000.0) / 2000.0).exp())
    };
    TubeBankReference {
        zukauskas,
        esdu,
        pressure: (1.0..=3.0e5).contains(&re).then_some(laminar + turbulent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bank_of_tubes_follows_the_published_correlations() {
        // The worked examples of the open `ht` library: Žukauskas at 1e4, Pr 7, in line, and ESDU at
        // 1.32e4 in air, 50 by 90 mm. Both are given with the correction for their few rows, which is
        // at most 3 %.
        let square = tube_bank(1.0e4, 7.0, (2.0, 2.0), false);
        assert!((square.zukauskas.unwrap() / 175.920 - 1.0).abs() < 0.03);
        let air = tube_bank(1.32e4, 0.71, (1.6, 2.9), true);
        assert!((air.esdu.unwrap() / 98.2563 - 1.0).abs() < 0.03);
        // By hand for 2 by 2 at 1e4: (2.5 + 1.2/1.15^1.08)/10 + 0.0032, and in line
        // ((0.22 + 1.2 0.53^0.6/1.15^1.3) 10^-0.235 + 0.03)/1e4^0.1 (1 - e^-5.5) + 0.0032.
        let staggered = tube_bank(1.0e4, 7.0, (2.0, 2.0), true);
        assert!((staggered.pressure.unwrap() - 0.3564).abs() < 5.0e-4);
        assert!((square.pressure.unwrap() - 0.2236).abs() < 5.0e-4);
        for (re, a, b) in [
            (0.0, 2.0, 2.0),
            (f64::NAN, 2.0, 2.0),
            (1.0e4, 1.0, 2.0),
            (1.0e4, 2.0, 0.5),
        ] {
            assert_eq!(tube_bank(re, 7.0, (a, b), true).pressure, None);
        }
        assert_eq!(tube_bank(1.0e4, 0.01, (2.0, 2.0), true).zukauskas, None);
        assert_eq!(tube_bank(1.0e6, 7.0, (2.0, 2.0), true).pressure, None);
    }
}
