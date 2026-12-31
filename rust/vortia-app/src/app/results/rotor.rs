// SPDX-License-Identifier: MIT OR Apache-2.0
//! The rotor card of the Results tab: what it takes to turn each rotor of the case, and which
//! walls take it.

use eframe::egui::{self, RichText};
use nodalia_theme::{Palette, font_size, space};
use vortia_post::{Case, RotorReport};

use super::duct;
use super::{Slot, card, muted, plain};
use crate::i18n::{tr, trf};

/// Four significant digits, without the zeros that say nothing.
fn four_digits(v: f64) -> String {
    let text = duct::four_digits(v);
    if text.contains('.') {
        let short = text.trim_end_matches('0').trim_end_matches('.');
        // A pressure that turns nothing is rounding, smaller than the last decimal shown.
        return if short == "-0" { "0" } else { short }.to_owned();
    }
    text
}

/// The rotors of the case, when it has any and has been solved.
pub(super) fn of(case: &Case, time: &str) -> Vec<RotorReport> {
    if time == "0" {
        return Vec::new();
    }
    case.rotors(time, None).unwrap_or_default()
}

/// What is said about a rotor.
struct Told {
    head: String,
    /// What there is to know, one value a row.
    values: Vec<[String; 2]>,
    /// The torque of each wall: its pressure, its friction and both.
    walls: Vec<[String; 4]>,
    notes: Vec<String>,
}

fn told(r: &RotorReport) -> Told {
    let flat = r.is_two_dimensional();
    let (torque, power) = match (r.per_unit_density, flat) {
        (false, false) => ("N·m", "W"),
        (false, true) => ("N·m/m", "W/m"),
        (true, false) => ("m⁵/s²", "m⁵/s³"),
        (true, true) => ("m⁴/s²", "m⁴/s³"),
    };
    let with = |v: f64, unit: &str| format!("{} {unit}", four_digits(v));
    let mut values = vec![
        [tr("Torque to turn it").to_owned(), with(r.torque(), torque)],
        [tr("Power").to_owned(), with(r.power(), power)],
    ];
    if let Some(number) = r.power_number() {
        let over = if flat { "ρN³D⁴" } else { "ρN³D⁵" };
        values.push([trf("Power over {}", &[&over]), four_digits(number)]);
    }
    if let Some(exact) = r.exact {
        values.push([
            tr("Exact torque between two cylinders").to_owned(),
            format!(
                "{} ({:+.1} %)",
                with(exact, torque),
                100.0 * (r.torque() / exact - 1.0)
            ),
        ]);
    }
    let walls = r.turning.iter().chain(&r.still).map(|w| {
        [
            w.patch.clone(),
            four_digits(w.pressure),
            four_digits(w.friction),
            four_digits(w.total()),
        ]
    });
    let mut notes = Vec::new();
    if let Some(s) = r.swinging {
        notes.push(trf(
            "The flow behind the blades swings: the torque is the mean of the last {} iterations, in which it went from {} to {}. The table is of the last one.",
            &[&s.iterations, &four_digits(s.least), &four_digits(s.most)],
        ));
    }
    if let Some(off) = r.imbalance() {
        notes.push(trf(
            "In a closed tank the walls that stand still take the torque the rotor gives. Here they differ by {} %.",
            &[&four_digits(100.0 * off.abs())],
        ));
    }
    if r.per_unit_density {
        notes.push(
            tr("The case does not say the density of its fluid: torque and power are divided by it.")
                .to_owned(),
        );
    }
    if flat {
        notes.push(tr(
            "This is a section, for each metre of blade: nothing comes in from above or below, as in a real tank, so its power is not that of a whole impeller.",
        ).to_owned());
    }
    notes.push(tr(
        "The blades stay where they are drawn while the fluid turns around them. If something fixed is near, another position gives a somewhat different torque.",
    ).to_owned());
    let turns = plain((r.speed * 30.0 / std::f64::consts::PI * 1.0e4).round() / 1.0e4);
    let across = four_digits(r.diameter);
    let reynolds = r.reynolds().map_or("–".to_owned(), |v| {
        if v < 100.0 {
            four_digits(v)
        } else {
            plain(v.round())
        }
    });
    Told {
        head: trf(
            "{} rpm, {} m across, Reynolds number {}",
            &[&turns, &across, &reynolds],
        ),
        values,
        walls: walls.collect(),
        notes,
    }
}

fn heads() -> [&'static str; 4] {
    [
        tr("Torque on each wall"),
        tr("Pressure"),
        tr("Friction"),
        tr("Total"),
    ]
}

pub(super) fn rotor_card(ui: &mut egui::Ui, p: &Palette, rotors: &Slot<Vec<RotorReport>>) {
    let Slot::Done(Ok(rotors)) = rotors else {
        return;
    };
    let small = |text: &str| RichText::new(text).size(font_size::SMALL).color(muted(p));
    for (i, r) in rotors.iter().enumerate() {
        let told = told(r);
        card(ui, p, |ui| {
            ui.label(RichText::new(tr("Rotor")).strong());
            ui.label(small(&told.head));
            ui.add_space(space::SM);
            egui::Grid::new(("results-rotor", i))
                .num_columns(2)
                .spacing([space::LG, space::XS])
                .striped(true)
                .show(ui, |ui| {
                    for [name, value] in &told.values {
                        ui.label(name);
                        ui.label(value);
                        ui.end_row();
                    }
                });
            ui.add_space(space::MD);
            egui::Grid::new(("results-rotor-walls", i))
                .num_columns(4)
                .spacing([space::LG, space::XS])
                .striped(true)
                .show(ui, |ui| {
                    for head in heads() {
                        ui.label(small(head));
                    }
                    ui.end_row();
                    for cells in &told.walls {
                        for cell in cells {
                            ui.label(cell);
                        }
                        ui.end_row();
                    }
                });
            ui.add_space(space::SM);
            for note in &told.notes {
                ui.label(small(note));
            }
        });
        ui.add_space(space::MD);
    }
}

/// The same for the written report.
pub(super) fn markdown(rotors: &[RotorReport]) -> String {
    let mut out = String::new();
    for r in rotors {
        let told = told(r);
        out.push_str(&format!("\n## {}\n\n{}\n\n", tr("Rotor"), told.head));
        for [name, value] in &told.values {
            out.push_str(&format!("- {name}: {value}\n"));
        }
        out.push_str(&format!(
            "\n| {} |\n|---|---|---|---|\n",
            heads().join(" | ")
        ));
        for cells in &told.walls {
            out.push_str(&format!("| {} |\n", cells.join(" | ")));
        }
        for note in &told.notes {
            out.push_str(&format!("\n{note}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_post::{Swinging, WallTorque};

    #[test]
    fn a_rotor_says_its_torque_its_units_and_what_it_leaves_out() {
        let wall = |patch: &str, pressure| WallTorque {
            patch: patch.to_owned(),
            pressure,
            friction: 0.0,
        };
        let mut rotor = RotorReport {
            zone: "rotor".to_owned(),
            speed: 4.0 * std::f64::consts::PI,
            diameter: 0.1,
            height: None,
            density: Some(998.0),
            viscosity: Some(1.0e-6),
            per_unit_density: false,
            turning: vec![wall("rotor", -0.05)],
            still: vec![wall("tank", 0.049)],
            closed: true,
            exact: None,
            swinging: None,
        };
        let text = markdown(std::slice::from_ref(&rotor));
        for word in ["120 rpm", "20000", "0.05 N·m/m", "| tank | 0.049", "2 %"] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert!(!text.contains("swings"));

        (rotor.per_unit_density, rotor.height) = (true, Some(0.02));
        rotor.swinging = Some(Swinging {
            mean: 0.04,
            least: 0.03,
            most: 0.06,
            iterations: 500,
        });
        let text = markdown(&[rotor]);
        for word in ["0.04 m⁵/s²", "ρN³D⁵", "last 500", "divided by it"] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert!(!text.contains("whole impeller"));
    }
}
