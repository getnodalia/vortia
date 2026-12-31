//! The tube bank card of the Results tab: the heat transfer and the pressure drop of a row beside
//! the correlations of heat exchangers, and how they are shared out around a tube.

use eframe::egui::{self, RichText};
use nodalia_theme::{Palette, font_size, space};
use vortia_eng::tube_bank::tube_bank;
use vortia_post::{Case, TubeBankRead, TubeBankReport, TubePoint};

use super::duct::four_digits;
use super::{Slot, card, muted, plain, plot};
use crate::i18n::{tr, trf};

/// The bank of tubes the case is, when it is one and it has been solved.
pub(super) fn of(case: &Case, time: &str) -> Option<TubeBankReport> {
    if time == "0" {
        return None;
    }
    case.tube_bank(time, case.tube_bank_wall()?).ok()
}

/// What is said about a bank: the lines of its table, and the notes under it.
struct Told {
    head: String,
    rows: Vec<[String; 4]>,
    notes: Vec<String>,
}

fn told(b: &TubeBankReport) -> Told {
    let (across, along) = b.pitch_ratios();
    let prandtl = b.heat.map_or(f64::NAN, |h| h.prandtl);
    let known = tube_bank(b.reynolds, prandtl, (across, along), b.staggered);
    let row = |name: &str, whose: &str, found: f64, expected: Option<f64>| match expected {
        Some(r) => [
            format!("{name} ({whose})"),
            four_digits(found),
            four_digits(r),
            format!("{:+.1} %", 100.0 * (found / r - 1.0)),
        ],
        None => [
            name.to_owned(),
            four_digits(found),
            "–".to_owned(),
            "–".to_owned(),
        ],
    };
    let mut rows = Vec::new();
    if let Some(h) = b.heat {
        let name = tr("Nusselt number");
        rows.push(row(name, "Žukauskas", h.nusselt, known.zukauskas));
        if known.esdu.is_some() {
            rows.push(row(name, "ESDU 73031", h.nusselt, known.esdu));
        }
    }
    rows.push(row(
        tr("Pressure drop of a row, over ρU²/2"),
        "Gaddis–Gnielinski",
        b.pressure_drop,
        known.pressure,
    ));
    let mut notes = vec![tr(
        "The speed is the mean one where the tubes leave the least room. The references are fits to measurements, which scatter by 15 to 25 %.",
    ).to_owned()];
    match b.read {
        TubeBankRead::Mean(time) => notes.push(trf(
            "These are means over {} s of a flow followed in time.",
            &[&four_digits(time)],
        )),
        TubeBankRead::Moment => notes.push(tr(
            "This is one moment of a flow that changes with time, not its mean. Solve it for longer, until it averages.",
        ).to_owned()),
        TubeBankRead::Steady if !b.staggered => notes.extend([
            tr(
                "Tubes in line: a steady flow runs straight between them and leaves still fluid behind each. In a real bank it swings and mixes, so the heat and the pressure drop can read half of what is measured.",
            ).to_owned(),
            tr("Create the case in time instead of steady to follow how it swings.").to_owned(),
        ]),
        TubeBankRead::Steady => {}
    }
    if b.is_beyond_what_time_mends() {
        notes.push(tr(
            "Tubes in line above a Reynolds number of about 50 000: even followed in time, the heat can read a third low and the pressure drop half of what is measured.",
        ).to_owned());
    }
    if b.y_plus > 5.0 {
        notes.push(tr(
            "Wall functions do not find well where the flow leaves a round tube: the heat can read 40 % low and the pressure drop 40 % high. Use a first cell at y+ = 1.",
        ).to_owned());
    }
    let (across, along) = (two_decimals(across), two_decimals(along));
    let reynolds = plain(b.reynolds.round());
    let sizes: [&dyn std::fmt::Display; 3] = [&across, &along, &reynolds];
    Told {
        head: if b.staggered {
            trf(
                "Staggered tubes, {} × {} diameters apart, Reynolds number {}",
                &sizes,
            )
        } else {
            trf(
                "Tubes in line, {} × {} diameters apart, Reynolds number {}",
                &sizes,
            )
        },
        rows,
        notes,
    }
}

/// A pitch, without the last digits a mesh of straight edges adds.
fn two_decimals(v: f64) -> String {
    plain((100.0 * v).round() / 100.0)
}

fn heads() -> [&'static str; 4] {
    ["", tr("This case"), tr("Reference"), tr("Difference")]
}

/// What can be drawn around a tube.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Around {
    #[default]
    Heat,
    Friction,
    Pressure,
}

impl Around {
    fn title(self) -> &'static str {
        match self {
            Around::Heat => tr("Nusselt number"),
            Around::Friction => tr("Friction coefficient"),
            Around::Pressure => tr("Pressure coefficient"),
        }
    }

    fn of(self, point: &TubePoint) -> Option<f64> {
        match self {
            Around::Heat => point.nusselt,
            Around::Friction => Some(point.friction),
            Around::Pressure => Some(point.pressure),
        }
    }
}

/// Around the first tube: every row of the period is the same.
fn around(b: &TubeBankReport, what: Around) -> Vec<(f64, f64)> {
    b.points
        .iter()
        .filter(|p| p.row == 0)
        .filter_map(|p| Some((p.angle, what.of(p)?)))
        .collect()
}

pub(super) fn tube_bank_card(
    ui: &mut egui::Ui,
    p: &Palette,
    bank: &Slot<Option<TubeBankReport>>,
    what: &mut Around,
) {
    let Slot::Done(Ok(Some(b))) = bank else {
        return;
    };
    let told = told(b);
    let small = |text: &str| RichText::new(text).size(font_size::SMALL).color(muted(p));
    card(ui, p, |ui| {
        ui.label(RichText::new(tr("Tube bank")).strong());
        ui.label(small(&told.head));
        ui.add_space(space::SM);
        egui::Grid::new("results-tube-bank")
            .num_columns(4)
            .spacing([space::LG, space::XS])
            .striped(true)
            .show(ui, |ui| {
                for head in heads() {
                    ui.label(small(head));
                }
                ui.end_row();
                for cells in &told.rows {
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
        ui.add_space(space::MD);
        ui.horizontal_wrapped(|ui| {
            ui.label(small(tr("Around a tube")));
            for choice in [Around::Heat, Around::Friction, Around::Pressure] {
                if choice != Around::Heat || b.heat.is_some() {
                    ui.selectable_value(what, choice, choice.title());
                }
            }
        });
        if b.heat.is_none() && *what == Around::Heat {
            *what = Around::Friction;
        }
        let run = around(b, *what);
        plot(ui, p, &[run], &|x| {
            trf("{}° from where the flow meets it", &[&plain(x.round())])
        });
    });
    ui.add_space(space::MD);
}

/// The same for the written report.
pub(super) fn markdown(b: &TubeBankReport) -> String {
    let told = told(b);
    let mut out = format!(
        "\n## {}\n\n{}\n\n| {} |\n|---|---|---|---|\n",
        tr("Tube bank"),
        told.head,
        heads().join(" | ")
    );
    for cells in &told.rows {
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    for note in &told.notes {
        out.push_str(&format!("\n{note}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_post::TubeBankHeat;

    fn bank(staggered: bool, y_plus: f64) -> TubeBankReport {
        let point = |row, angle| TubePoint {
            row,
            angle,
            pressure: -0.5,
            friction: 0.1,
            nusselt: Some(12.0),
        };
        TubeBankReport {
            diameter: 0.01,
            pitches: (0.020_001, 0.02),
            staggered,
            rows: 2,
            speeds: (0.005, 0.01),
            reynolds: 99.7,
            pressure_drop: 0.76,
            heat: Some(TubeBankHeat {
                prandtl: 6.99,
                bulk: (300.0, 310.0),
                wall_temperature: 400.0,
                isothermal: true,
                nusselt: 10.56,
            }),
            y_plus,
            read: TubeBankRead::Steady,
            points: vec![point(0, 1.0), point(0, 179.0), point(1, 1.0)],
        }
    }

    #[test]
    fn a_bank_of_tubes_is_set_beside_the_correlations() {
        let b = bank(true, 0.2);
        let seen = told(&b);
        assert_eq!(
            seen.head,
            "Staggered tubes, 2 × 2 diameters apart, Reynolds number 100"
        );
        assert_eq!(seen.rows.len(), 3);
        assert_eq!(seen.rows[0][1], "10.56");
        assert!(seen.rows[0][3].starts_with("-20"), "{:?}", seen.rows[0]);
        assert_eq!(seen.notes.len(), 1);
        assert_eq!(told(&bank(false, 0.2)).notes.len(), 3);
        let read = |read| {
            let mut b = bank(false, 0.2);
            b.read = read;
            told(&b).notes[1..].join(" ")
        };
        assert_eq!(
            read(TubeBankRead::Mean(1.2)),
            "These are means over 1.200 s of a flow followed in time."
        );
        assert!(read(TubeBankRead::Moment).contains("one moment"));
        // Fast tubes in line are not mended by time; staggered ones need no mending.
        let fast = |staggered| {
            let mut b = bank(staggered, 0.2);
            (b.read, b.reynolds) = (TubeBankRead::Mean(1.2), 1.0e5);
            told(&b).notes.join(" ").contains("a third low")
        };
        assert!(fast(false) && !fast(true));
        assert_eq!(told(&bank(true, 30.0)).notes.len(), 2);
        assert_eq!(around(&b, Around::Heat), [(1.0, 12.0), (179.0, 12.0)]);

        // Without heat there is only the pressure drop, and outside the correlations no reference.
        let cold = TubeBankReport {
            heat: None,
            reynolds: 1.0e6,
            ..b.clone()
        };
        let seen = told(&cold);
        assert_eq!(seen.rows.len(), 1);
        assert_eq!(seen.rows[0][2], "–");
        assert!(
            markdown(&b)
                .lines()
                .filter(|l| l.starts_with('|'))
                .all(|l| l.matches('|').count() == 5)
        );
    }
}
