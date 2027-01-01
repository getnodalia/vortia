// SPDX-License-Identifier: MIT OR Apache-2.0
//! The rotor card of the Results tab: what it takes to turn each rotor of the case, and which
//! walls take it.

use eframe::egui::{self, RichText};
use nodalia_theme::{Palette, font_size, space};
use vortia_post::{Case, Over, Pumped, RotorReport, Way};

use super::duct;
use super::{KeyFigures, Slot, card, muted, plain, said};
use crate::i18n::{tr, trf};

/// Four significant digits, without the zeros that say nothing.
fn four_digits(v: f64) -> String {
    let text = duct::four_digits(v);
    if text.contains('.') && !text.contains('e') {
        return text.trim_end_matches('0').trim_end_matches('.').to_owned();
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

/// The units of the torque and of the power.
fn units(r: &RotorReport) -> (&'static str, &'static str) {
    match (r.per_unit_density, r.is_two_dimensional()) {
        (false, false) => ("N·m", "W"),
        (false, true) => ("N·m/m", "W/m"),
        (true, false) => ("m⁵/s²", "m⁵/s³"),
        (true, true) => ("m⁴/s²", "m⁴/s³"),
    }
}

/// How fast it turns, its size and its Reynolds number.
fn head(r: &RotorReport) -> String {
    let turns = plain((r.speed * 30.0 / std::f64::consts::PI * 1.0e4).round() / 1.0e4);
    let reynolds = |v: f64| {
        if v < 100.0 {
            four_digits(v)
        } else {
            plain(v.round())
        }
    };
    trf(
        "{} rpm, {} m across, Reynolds number {}",
        &[
            &turns,
            &four_digits(r.diameter),
            &r.reynolds().map_or("–".to_owned(), reynolds),
        ],
    )
}

/// How much a rotor pushes, and which way.
fn pushed(p: Pumped) -> String {
    let way = match p.way {
        Way::Outwards => tr("outwards"),
        Way::Down => tr("downwards"),
        Way::Up => tr("upwards"),
        Way::Along => tr("along the axis"),
    };
    format!("{} m³/s {way}", four_digits(p.flow))
}

fn percent(part: f64) -> String {
    format!("{:.1} %", 100.0 * part)
}

/// The figures a rotor is judged by, for the panel beside the picture.
pub(super) fn figures(r: &RotorReport) -> KeyFigures {
    let (torque, power) = units(r);
    let mut rows = vec![(
        tr("Power").to_owned(),
        format!("{} {power}", said(r.power())),
    )];
    if let Some(t) = r.through {
        rows.push((
            tr("Head").to_owned(),
            format!("{} m", four_digits(t.head())),
        ));
    }
    if let Some(part) = r.efficiency() {
        rows.push((tr("Hydraulic efficiency").to_owned(), percent(part)));
    }
    // Of a whole turbine, what its catalogue and the papers give.
    if let Some(number) = r.power_number().filter(|_| !r.is_two_dimensional()) {
        rows.push((trf("Power over {}", &[&"ρN³D⁵"]), four_digits(number)));
    }
    if let Some(number) = r.flow_number() {
        rows.push((trf("Flow over {}", &[&"ND³"]), four_digits(number)));
    }
    // The picture shows less than the figures tell.
    if r.passages > 1 {
        let part = format!("1/{}", r.passages);
        rows.push((tr("Only the part that repeats").to_owned(), part));
    }
    KeyFigures {
        title: tr("Torque to turn it"),
        value: said(r.torque()),
        unit: torque.to_owned(),
        line: head(r),
        rows,
    }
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
    let (torque, power) = units(r);
    let with = |v: f64, unit: &str| format!("{} {unit}", four_digits(v));
    let mut values = vec![
        [tr("Torque to turn it").to_owned(), with(r.torque(), torque)],
        [tr("Power").to_owned(), with(r.power(), power)],
    ];
    if let Some(t) = r.through {
        let flow = if flat { "m³/s/m" } else { "m³/s" };
        values.push([tr("Volume flow").to_owned(), with(t.flow, flow)]);
        let (rise, unit) = match r.density.filter(|_| !r.per_unit_density) {
            Some(density) => (t.rise * density, "Pa"),
            None => (t.rise, "m²/s²"),
        };
        values.push([
            tr("Rise of the total pressure").to_owned(),
            with(rise, unit),
        ]);
        values.push([tr("Head").to_owned(), with(t.head(), "m")]);
    }
    if let Some(part) = r.efficiency() {
        values.push([tr("Hydraulic efficiency").to_owned(), percent(part)]);
    }
    if let Some(number) = r.power_number() {
        let over = if flat { "ρN³D⁴" } else { "ρN³D⁵" };
        values.push([trf("Power over {}", &[&over]), four_digits(number)]);
    }
    if let (Some(pumped), Some(number)) = (r.pumped, r.flow_number()) {
        values.push([tr("What the blades push").to_owned(), pushed(pumped)]);
        values.push([trf("Flow over {}", &[&"ND³"]), four_digits(number)]);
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
    // What is far below the torque of the shaft is rounding.
    let part = |v: f64| {
        let nothing = v.abs() < 1.0e-6 * r.torque().abs();
        four_digits(if nothing { 0.0 } else { v })
    };
    let walls = r.turning.iter().chain(&r.still).map(|w| {
        let [pressure, friction, total] = [w.pressure, w.friction, w.total()].map(part);
        [w.patch.clone(), pressure, friction, total]
    });
    let mut notes = Vec::new();
    if let Some(s) = r.swinging {
        let (least, most) = (four_digits(s.least), four_digits(s.most));
        notes.push(match s.over {
            Over::Iterations(n) => trf(
                "The flow behind the blades swings: the torque is the mean of the last {} iterations, in which it went from {} to {}. The table is of the last one.",
                &[&n, &least, &most],
            ),
            Over::Turn => trf(
                "The torque is the mean of the last turn, in which it went from {} to {}. The table is of its last moment.",
                &[&least, &most],
            ),
        });
    }
    if r.passages > 1 {
        notes.push(trf(
            "One part of {} is solved, and what leaves through one of its sides comes in through the other: the figures are those of all of them.",
            &[&r.passages],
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
    // Two smooth cylinders have no blades: neither of these is about them.
    let bladed = r.exact.is_none();
    if r.efficiency().is_some() {
        notes.push(tr(
            "The efficiency leaves out what leaks back past the wheel and what rubs on the outside of its discs: a real machine has less.",
        ).to_owned());
    }
    if flat && !r.closed {
        notes.push(tr("This is a section: its flow, torque and power are those of each metre along the axis.").to_owned());
    }
    if flat && bladed && r.closed {
        notes.push(tr(
            "This is a section, for each metre of blade: nothing comes in from above or below, as in a real tank, so its power is not that of a whole impeller.",
        ).to_owned());
    }
    if bladed {
        notes.push(tr(
        "The blades stay where they are drawn while the fluid turns around them. If something fixed is near, another position gives a somewhat different torque.",
        ).to_owned());
    }
    Told {
        head: head(r),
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
        card(ui, |ui| {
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
            passages: 1,
            turning: vec![wall("rotor", -0.05)],
            still: vec![wall("tank", 0.049)],
            closed: true,
            exact: None,
            swinging: None,
            through: None,
            pumped: None,
        };
        let text = markdown(std::slice::from_ref(&rotor));
        for word in ["120 rpm", "20000", "0.05 N·m/m", "| tank | 0.049", "2 %"] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert!(!text.contains("swings") && !text.contains("One part of"));
        rotor.passages = 6;
        let text = markdown(std::slice::from_ref(&rotor));
        assert!(text.contains("One part of 6 is solved"), "{text}");
        let (_, part) = figures(&rotor).rows.pop().unwrap();
        assert_eq!(part, "1/6");
        rotor.passages = 1;
        let panel = figures(&rotor);
        assert_eq!(
            (panel.value.as_str(), panel.unit.as_str()),
            ("0.05000", "N·m/m")
        );
        assert_eq!(
            panel.rows.len(),
            1,
            "a section has no power number to compare"
        );

        (rotor.per_unit_density, rotor.height) = (true, Some(0.02));
        rotor.swinging = Some(Swinging {
            mean: 0.04,
            least: 0.03,
            most: 0.06,
            over: vortia_post::Over::Iterations(500),
        });
        assert_eq!(figures(&rotor).rows.len(), 2);
        let text = markdown(std::slice::from_ref(&rotor));
        for word in ["0.04 m⁵/s²", "ρN³D⁵", "last 500", "divided by it"] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert!(!text.contains("whole impeller"));

        // A pump: 3 l/s that gain 24 m2/s2 for 1000 kg/m3 and 80 W.
        (rotor.per_unit_density, rotor.density) = (false, Some(1000.0));
        (rotor.closed, rotor.swinging) = (false, None);
        rotor.speed = 80.0 / 0.05;
        rotor.through = Some(vortia_post::Through {
            flow: 3.0e-3,
            rise: 24.0,
        });
        let text = markdown(std::slice::from_ref(&rotor));
        for word in ["0.003 m³/s", "24000 Pa", "2.447 m", "90.0 %", "leaks back"] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert_eq!(figures(&rotor).rows.len(), 4);
    }
}
