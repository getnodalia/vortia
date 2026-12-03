// SPDX-License-Identifier: GPL-3.0-or-later
//! The time response of a structure on the Structures page: what load acts and how, and what the
//! structure does under it. The engine is `vortia_struct::dynamic`; this holds the choices the
//! person makes and turns them into an excitation, where it can be tested without a window.

use vortia_struct::{Excitation, Modal, Pulse};

/// How many time steps a response keeps: enough for a smooth playback.
pub const STEPS: usize = 480;
/// How many modes carry the response.
pub const MODES: usize = 12;
/// How many periods of the lowest mode a response follows to begin with.
const PERIODS: f64 = 6.0;

/// The shapes of load in time the page offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// Applied at once and kept.
    #[default]
    Step,
    /// Grows to the full load and is kept.
    Ramp,
    /// A force that alternates.
    Harmonic,
    /// Half a sine wave, then nothing.
    HalfSine,
    /// The full load for a while, then nothing.
    Rectangular,
    /// No load: the structure is let go from its statically deformed shape.
    Release,
}

impl Kind {
    /// The kinds in the order of the list.
    pub const ALL: [Kind; 6] = [
        Kind::Step,
        Kind::Ramp,
        Kind::Harmonic,
        Kind::HalfSine,
        Kind::Rectangular,
        Kind::Release,
    ];

    /// The name in the list.
    pub fn title(self) -> &'static str {
        match self {
            Kind::Step => "Sudden load",
            Kind::Ramp => "Ramp",
            Kind::Harmonic => "Harmonic force",
            Kind::HalfSine => "Half-sine pulse",
            Kind::Rectangular => "Rectangular pulse",
            Kind::Release => "Release from the static shape",
        }
    }
}

/// What the person chose: the load in time, the damping and how long to follow.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    /// The shape of the load in time.
    pub kind: Kind,
    /// The rise time of a ramp (s).
    pub rise: f64,
    /// The frequency of a harmonic force (Hz).
    pub frequency: f64,
    /// The length of a pulse (s).
    pub length: f64,
    /// The damping of every mode, as a share of the critical one (0 to 0.99).
    pub damping: f64,
    /// The time followed (s).
    pub duration: f64,
}

impl Setup {
    /// A first choice for a structure with these modes: a sudden load, 5 % damping, six periods
    /// of the lowest mode, and a ramp, a force or a pulse that is in step with that mode.
    pub fn seeded(modal: &Modal) -> Self {
        let first = modal.modes.first();
        let period = first.map_or(1.0, |m| m.period);
        let frequency = first.map_or(1.0, |m| m.frequency);
        Self {
            kind: Kind::Step,
            rise: 2.0 * period,
            frequency,
            length: 0.5 * period,
            damping: 0.05,
            duration: PERIODS * period,
        }
    }

    /// The excitation for the engine.
    pub fn excitation(&self) -> Excitation {
        let pulse = match self.kind {
            Kind::Step => Pulse::Step,
            Kind::Ramp => Pulse::Ramp { rise: self.rise },
            Kind::Harmonic => Pulse::Harmonic {
                frequency: self.frequency,
            },
            Kind::HalfSine => Pulse::HalfSine {
                duration: self.length,
            },
            Kind::Rectangular => Pulse::Rectangular {
                duration: self.length,
            },
            Kind::Release => Pulse::Release,
        };
        Excitation {
            pulse,
            damping: self.damping,
            duration: self.duration,
            steps: STEPS,
            modes: MODES,
        }
    }

    /// Keeps every number inside what the engine accepts, for a field the person is dragging.
    pub fn clamp(&mut self) {
        let positive = |v: &mut f64| *v = if v.is_finite() { v.max(1e-6) } else { 1.0 };
        positive(&mut self.rise);
        positive(&mut self.frequency);
        positive(&mut self.length);
        positive(&mut self.duration);
        self.damping = if self.damping.is_finite() {
            self.damping.clamp(0.0, vortia_struct::dynamic::MAX_DAMPING)
        } else {
            0.05
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_struct::{modal, solve, text::parse};

    const TIP: &str = "material Light e=210 rho=0\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 2 0\nmember AB A B\nsupport A fixed\nmass B m=100\n\
        load node B fx=0 fy=-1 mz=0\n";

    #[test]
    fn the_first_choice_is_scaled_to_the_lowest_mode() {
        let model = parse(TIP).unwrap();
        let found = modal(&model, 3).unwrap();
        let setup = Setup::seeded(&found);
        let period = found.modes[0].period;
        assert!((setup.duration - PERIODS * period).abs() < 1e-12);
        assert!((setup.frequency - found.modes[0].frequency).abs() < 1e-12);
        assert_eq!(setup.kind, Kind::Step);
    }

    #[test]
    fn every_kind_becomes_an_excitation_the_engine_accepts() {
        let model = parse(TIP).unwrap();
        let solution = solve(&model).unwrap();
        let found = modal(&model, 3).unwrap();
        let mut setup = Setup::seeded(&found);
        for kind in Kind::ALL {
            setup.kind = kind;
            let d = vortia_struct::respond(&model, &solution, &setup.excitation())
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert_eq!(d.times.len(), STEPS);
        }
    }

    #[test]
    fn a_dragged_field_can_never_make_the_engine_refuse() {
        let model = parse(TIP).unwrap();
        let solution = solve(&model).unwrap();
        let found = modal(&model, 3).unwrap();
        let mut setup = Setup::seeded(&found);
        setup.rise = -3.0;
        setup.frequency = f64::NAN;
        setup.length = 0.0;
        setup.duration = f64::INFINITY;
        setup.damping = 7.0;
        setup.clamp();
        for kind in Kind::ALL {
            setup.kind = kind;
            assert!(
                vortia_struct::respond(&model, &solution, &setup.excitation()).is_ok(),
                "{kind:?}"
            );
        }
    }
}
