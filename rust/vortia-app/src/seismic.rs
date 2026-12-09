// SPDX-License-Identifier: GPL-3.0-or-later
//! The Seismic view of the Structures page: what ground motion shakes the structure and how the
//! modes are combined. The engine is `vortia_struct::spectral`; this holds the choices the person
//! makes and turns them into a spectrum, where it can be tested without a window.

use vortia_struct::SpaceDirection;
use vortia_struct::spectral::{
    Combination, Direction, G, Ground, Kind, MAX_BEHAVIOUR, MAX_DAMPING, Seismic, Spectrum,
};

/// How many modes carry the response.
pub const MODES: usize = 12;
/// How many periods the spectrum plot reaches at least (s).
pub const PLOT_PERIODS: f64 = 4.0;

/// How the modes are put together, as the page names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rule {
    /// Square root of the sum of squares.
    Srss,
    /// Complete quadratic combination.
    #[default]
    Cqc,
}

impl Rule {
    /// The rules in the order of the list.
    pub const ALL: [Rule; 2] = [Rule::Cqc, Rule::Srss];

    /// The name in the list.
    pub fn title(self) -> &'static str {
        match self {
            Rule::Srss => "SRSS (modes far apart)",
            Rule::Cqc => "CQC (any modes)",
        }
    }
}

/// The title of a ground type in the list.
pub fn ground_title(ground: Ground) -> &'static str {
    match ground {
        Ground::A => "A · Rock",
        Ground::B => "B · Very dense sand or stiff clay",
        Ground::C => "C · Dense sand or stiff clay",
        Ground::D => "D · Loose sand or soft clay",
        Ground::E => "E · Soft alluvium over stiffer ground",
    }
}

/// The title of a spectrum type in the list.
pub fn kind_title(kind: Kind) -> &'static str {
    match kind {
        Kind::One => "Type 1 (large, distant earthquakes)",
        Kind::Two => "Type 2 (small, near earthquakes)",
    }
}

/// The title of a direction in the list.
pub fn direction_title(direction: Direction) -> &'static str {
    match direction {
        Direction::Horizontal => "Horizontal",
        Direction::Vertical => "Vertical",
    }
}

/// The axes a space frame can be shaken along, in the order of the list.
pub const AXES: [SpaceDirection; 3] = [SpaceDirection::X, SpaceDirection::Y, SpaceDirection::Z];

/// The title of an axis in the list.
pub fn axis_title(axis: SpaceDirection) -> &'static str {
    match axis {
        SpaceDirection::X => "Along X (horizontal)",
        SpaceDirection::Y => "Along Y (vertical)",
        SpaceDirection::Z => "Along Z (horizontal)",
    }
}

/// The spectrum shape that drives an axis: the vertical one for Y, the horizontal one otherwise.
pub fn axis_direction(axis: SpaceDirection) -> Direction {
    match axis {
        SpaceDirection::Y => Direction::Vertical,
        _ => Direction::Horizontal,
    }
}

/// What the person chose.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    /// The ground type.
    pub ground: Ground,
    /// The spectrum type.
    pub kind: Kind,
    /// The direction of the base motion.
    pub direction: Direction,
    /// The design ground acceleration as a share of gravity.
    pub acceleration: f64,
    /// The damping ratio of the structure (0.05 is the reference).
    pub damping: f64,
    /// The behaviour factor `q` (1 is the elastic spectrum).
    pub behaviour: f64,
    /// How the modes are combined.
    pub rule: Rule,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            ground: Ground::B,
            kind: Kind::One,
            direction: Direction::Horizontal,
            acceleration: 0.25,
            damping: 0.05,
            behaviour: 1.0,
            rule: Rule::Cqc,
        }
    }
}

impl Setup {
    /// The spectrum for the engine.
    pub fn spectrum(&self) -> Spectrum {
        Spectrum::Eurocode {
            acceleration: self.acceleration * G,
            ground: self.ground,
            kind: self.kind,
            damping: self.damping,
            behaviour: self.behaviour,
        }
    }

    /// The way of combining the modes for the engine.
    pub fn combination(&self) -> Combination {
        match self.rule {
            Rule::Srss => Combination::Srss,
            Rule::Cqc => Combination::Cqc {
                damping: self.damping,
            },
        }
    }

    /// Keeps every number inside what the engine accepts, for a field the person is dragging.
    pub fn clamp(&mut self) {
        let fix = |v: &mut f64, lo: f64, hi: f64, or: f64| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
        };
        fix(&mut self.acceleration, 0.001, 5.0, 0.25);
        fix(&mut self.damping, 0.0, MAX_DAMPING, 0.05);
        fix(&mut self.behaviour, 1.0, MAX_BEHAVIOUR, 1.0);
    }
}

/// The displacements of the whole structure at the peak, with the signs of the mode that moves
/// each component most: the combination itself has no sign, and a drawing needs a side.
pub fn envelope_shape(result: &Seismic) -> Vec<[f64; 3]> {
    result
        .displacements
        .iter()
        .enumerate()
        .map(|(node, d)| {
            let mut out = [0.0; 3];
            for (c, slot) in out.iter_mut().enumerate() {
                let sign = result
                    .modes
                    .iter()
                    .filter_map(|m| m.shape.get(node).and_then(|s| s.get(c)).copied())
                    .fold((0.0_f64, 1.0_f64), |(big, sign), v| {
                        if v.abs() > big {
                            (v.abs(), v.signum())
                        } else {
                            (big, sign)
                        }
                    })
                    .1;
                *slot = d.get(c).copied().unwrap_or(0.0) * sign;
            }
            out
        })
        .collect()
}

/// The longest period the spectrum plot reaches: the standard's 4 s, or past the longest mode.
pub fn plot_reach(periods: impl Iterator<Item = f64>) -> f64 {
    PLOT_PERIODS.max(1.2 * periods.fold(0.0_f64, f64::max))
}

/// The peak displacements of a space frame with the signs of the mode that moves each component
/// most, as the shape a drawing can show: the combination itself has no sign.
// The six components of a node are indexed by 0..6: no input decides the index.
#[allow(clippy::indexing_slicing)]
pub fn space_envelope_shape(result: &vortia_struct::SpaceSeismic) -> Vec<[f64; 6]> {
    result
        .displacements
        .iter()
        .enumerate()
        .map(|(node, d)| {
            std::array::from_fn(|c| {
                let sign = result
                    .modes
                    .iter()
                    .filter_map(|m| m.shape.get(node).map(|s| s[c]))
                    .fold((0.0_f64, 1.0_f64), |(big, sign), v| {
                        if v.abs() > big {
                            (v.abs(), v.signum())
                        } else {
                            (big, sign)
                        }
                    })
                    .1;
                d[c] * sign
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_struct::{spectral::analyse, text::parse};

    const TIP: &str = "material Light e=210 rho=0\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 2 0\nmember AB A B\nsupport A fixed\nmass B m=100\n";

    #[test]
    fn the_first_choice_is_a_standard_spectrum_the_engine_accepts() {
        let setup = Setup::default();
        assert!(setup.spectrum().check().is_ok());
        let model = parse(TIP).unwrap();
        let out = analyse(
            &model,
            &setup.spectrum(),
            Direction::Vertical,
            setup.combination(),
            MODES,
        )
        .unwrap();
        assert!(out.base_shear > 0.0);
    }

    #[test]
    fn a_dragged_field_can_never_make_the_engine_refuse() {
        let mut setup = Setup {
            acceleration: f64::NAN,
            damping: 9.0,
            behaviour: -2.0,
            ..Setup::default()
        };
        setup.clamp();
        assert!(setup.spectrum().check().is_ok());
        setup.acceleration = f64::INFINITY;
        setup.damping = -1.0;
        setup.behaviour = 1e9;
        setup.clamp();
        let model = parse(TIP).unwrap();
        for rule in Rule::ALL {
            setup.rule = rule;
            assert!(
                analyse(
                    &model,
                    &setup.spectrum(),
                    Direction::Vertical,
                    setup.combination(),
                    MODES
                )
                .is_ok(),
                "{rule:?}"
            );
        }
    }

    #[test]
    fn the_envelope_keeps_the_size_of_the_combination_and_the_side_of_the_main_mode() {
        let model = parse(TIP).unwrap();
        let setup = Setup::default();
        let out = analyse(
            &model,
            &setup.spectrum(),
            Direction::Vertical,
            setup.combination(),
            MODES,
        )
        .unwrap();
        let shape = envelope_shape(&out);
        for (s, d) in shape.iter().zip(&out.displacements) {
            for c in 0..3 {
                assert!((s[c].abs() - d[c]).abs() < 1e-12);
            }
        }
        let main = out.modes[0].shape[1][1];
        assert_eq!(shape[1][1].signum(), main.signum());
        assert!(plot_reach(out.modes.iter().map(|m| m.period)) >= PLOT_PERIODS);
    }

    #[test]
    fn a_space_envelope_keeps_the_size_of_the_combination_and_the_side_of_the_main_mode() {
        use vortia_struct::{SpaceDirection, parse_space, space_seismic};
        let model = parse_space(
            "material Steel e=210 fy=0 rho=7850\nsection S rect b=80 h=80\n\
             node A 0 0 0\nnode B 0 3 0\nmember c A B\nsupport A fixed\nmass B m=50000\n",
        )
        .unwrap();
        let setup = Setup::default();
        let out = space_seismic(
            &model,
            &setup.spectrum(),
            SpaceDirection::X,
            setup.combination(),
            MODES,
        )
        .unwrap();
        let shape = space_envelope_shape(&out);
        assert_eq!(shape.len(), 2);
        for (s, d) in shape.iter().zip(&out.displacements) {
            for c in 0..6 {
                assert!((s[c].abs() - d[c]).abs() < 1e-12);
            }
        }
        let main = out.modes[0].shape[1][0];
        assert_eq!(shape[1][0].signum(), main.signum());
    }

    #[test]
    fn every_title_is_in_spanish() {
        use crate::i18n::{Lang, translate};
        let mut names: Vec<&'static str> = Vec::new();
        names.extend(Ground::ALL.iter().map(|g| ground_title(*g)));
        names.extend([Kind::One, Kind::Two].iter().map(|k| kind_title(*k)));
        names.extend(Rule::ALL.iter().map(|r| r.title()));
        names.extend(AXES.iter().map(|a| axis_title(*a)));
        let missing: Vec<_> = names
            .into_iter()
            .filter(|n| translate(Lang::Es, n) == *n)
            .collect();
        assert!(missing.is_empty(), "no Spanish for {missing:?}");
    }
}
