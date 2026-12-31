//! The duct card of the Results tab: the heat transfer and the friction of a pipe or a channel where
//! its flow has settled, beside the exact laminar values or the correlations of a smooth pipe.

use eframe::egui::{self, RichText};
use nodalia_theme::{Palette, font_size, space};
use vortia_eng::thermal::{WallCondition, settled_duct};
use vortia_post::{Case, DuctReport};

use super::{Slot, card, muted, plain};
use crate::i18n::{tr, trf};

/// The duct the case is, when it is one with a flow that carries heat and it has been solved.
pub(super) fn of(case: &Case, time: &str) -> Option<DuctReport> {
    if time == "0" {
        return None;
    }
    case.duct(time, case.duct_wall()?).ok()
}

/// Four digits: more than the correlations are good for, and enough to see two meshes differ.
pub(super) fn four_digits(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return plain(v);
    }
    if v.abs() < 1.0e-4 {
        return format!("{v:.3e}");
    }
    let decimals = (3.0 - v.abs().log10().floor()).clamp(0.0, 9.0) as usize;
    format!("{v:.decimals$}")
}

/// What is said about a duct: the lines of its table, and the notes under it.
struct Told {
    head: String,
    rows: Vec<[String; 4]>,
    notes: Vec<String>,
}

fn told(d: &DuctReport) -> Option<Told> {
    let end = d.developed()?;
    let start = d.stations.first()?.x;
    let wall = if d.wall_is_isothermal() {
        WallCondition::ConstantTemperature
    } else {
        WallCondition::ConstantFlux
    };
    let reference = settled_duct(d.reynolds, d.prandtl, d.round, wall);
    let row = |name: &str, found: f64, expected: Option<f64>| {
        let (value, off) = expected.map_or_else(
            || ("–".to_owned(), "–".to_owned()),
            |r| {
                (
                    four_digits(r),
                    format!("{:+.1} %", 100.0 * (found / r - 1.0)),
                )
            },
        );
        [name.to_owned(), four_digits(found), value, off]
    };
    let mut notes = Vec::new();
    notes.push(match reference {
        Some(r) if r.exact => tr("The reference is the exact laminar solution.").to_owned(),
        Some(_) => tr(
            "The reference is a smooth pipe: Gnielinski's correlation for the heat, within about 10 %, and Petukhov's for the friction.",
        )
        .to_owned(),
        None => tr(
            "Between Reynolds numbers of 2300 and 3000 a duct is neither laminar nor turbulent: no correlation holds there.",
        )
        .to_owned(),
    });
    if d.is_between_wall_treatments() {
        notes.push(
            tr("The first cells are neither inside the layer at the wall (y+ up to 5) nor beyond it (30 or more): the heat and the friction can read 20 % low.")
                .to_owned(),
        );
    }
    if d.still_changing()
        .is_some_and(|(nu, f)| !(nu.abs() < 0.02 && f.abs() < 0.02))
    {
        notes.push(
            tr("The flow has not settled along the duct: make it longer to compare.").to_owned(),
        );
    }
    Some(Told {
        head: trf(
            "Reynolds number {}, {} diameters from the inlet",
            &[
                &plain(d.reynolds.round()),
                &format!("{:.0}", (end.x - start) / d.hydraulic_diameter),
            ],
        ),
        rows: vec![
            row(
                tr("Nusselt number"),
                end.nusselt,
                reference.and_then(|r| r.nusselt),
            ),
            row(
                tr("Friction factor f"),
                end.friction,
                reference.map(|r| r.friction),
            ),
        ],
        notes,
    })
}

fn heads() -> [&'static str; 4] {
    ["", tr("This case"), tr("Reference"), tr("Difference")]
}

pub(super) fn duct_card(ui: &mut egui::Ui, p: &Palette, duct: &Slot<Option<DuctReport>>) {
    let Slot::Done(Ok(Some(d))) = duct else {
        return;
    };
    let Some(told) = told(d) else {
        return;
    };
    let small = |text: &str| RichText::new(text).size(font_size::SMALL).color(muted(p));
    card(ui, |ui| {
        ui.label(RichText::new(tr("Duct")).strong());
        ui.label(small(&told.head));
        ui.add_space(space::SM);
        egui::Grid::new("results-duct")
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
    });
    ui.add_space(space::MD);
}

/// The same for the written report.
pub(super) fn markdown(d: &DuctReport) -> String {
    let Some(told) = told(d) else {
        return String::new();
    };
    let mut out = format!(
        "\n## {}\n\n{}\n\n| {} |\n|---|---|---|---|\n",
        tr("Duct"),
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
    use vortia_post::DuctStation;

    fn duct(reynolds: f64, y_plus: f64) -> DuctReport {
        let station = |x: f64| DuctStation {
            x,
            speed: 1.0,
            bulk_temperature: 300.0,
            wall_temperature: 320.0,
            heat_flux: 1.0,
            nusselt: 100.0,
            friction: 0.02,
        };
        DuctReport {
            stations: (0..11).map(|i| station(0.1 * f64::from(i))).collect(),
            hydraulic_diameter: 0.02,
            reynolds,
            prandtl: 5.83,
            round: true,
            y_plus,
        }
    }

    #[test]
    fn a_duct_is_set_beside_what_holds_for_it() {
        let water = told(&duct(23_300.0, 1.5)).unwrap();
        assert_eq!(
            water.head,
            "Reynolds number 23300, 45 diameters from the inlet"
        );
        assert!(water.rows[0][3].starts_with('-'), "{:?}", water.rows[0]);
        assert_eq!(water.notes.len(), 1);
        assert_eq!(told(&duct(23_300.0, 15.0)).unwrap().notes.len(), 2);
        let between = told(&duct(2500.0, 1.5)).unwrap();
        assert_eq!(between.rows[0][2], "–");
        assert!(told(&duct(1000.0, 1.0)).unwrap().rows[0][2] == "3.657");
        assert_eq!(water.rows[0][1], "100.0");
        assert_eq!(water.rows[1][1], "0.02000");
        let text = markdown(&duct(1000.0, 1.0));
        assert!(
            text.lines()
                .filter(|l| l.starts_with('|'))
                .all(|l| l.matches('|').count() == 5)
        );
    }
}
