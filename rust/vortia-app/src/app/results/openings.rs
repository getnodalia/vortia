//! The "Inlets and outlets" card of the Results tab: what goes through each opening of the flow,
//! at what pressure and how warm.

use eframe::egui::{self, RichText};
use nodalia_theme::{Palette, font_size, space};
use vortia_post::{Case, OpeningsReport};

use super::duct::four_digits;
use super::{Slot, card, muted};
use crate::i18n::{tr, trf};

/// The openings of a solved flow that has more than one.
pub(super) fn of(case: &Case, time: &str) -> Option<OpeningsReport> {
    if time == "0" {
        return None;
    }
    let report = case.openings(time).ok()?;
    (report.openings.len() > 1).then_some(report)
}

/// The table and the lines under it.
struct Told {
    heads: Vec<String>,
    rows: Vec<Vec<String>>,
    notes: Vec<String>,
}

fn told(r: &OpeningsReport) -> Told {
    let heat = r.openings.iter().any(|o| o.temperature.is_some());
    let total = r.openings.iter().any(|o| o.total_pressure.is_some());
    let (flow, pressure) = if r.kinematic {
        ("m³/s", "m²/s²")
    } else {
        ("kg/s", "Pa")
    };
    let mut heads = vec![
        String::new(),
        format!("{} ({flow})", tr("Flow out")),
        format!("{} (m/s)", tr("Speed")),
        format!("{} ({pressure})", tr("Pressure")),
    ];
    if total {
        heads.push(format!("{} ({pressure})", tr("Total pressure")));
    }
    if heat {
        heads.push(format!("{} (K)", tr("Temperature")));
        heads.push(format!("{} (K)", tr("Spread")));
    }
    let maybe = |v: Option<f64>| v.map_or_else(|| "–".to_owned(), four_digits);
    let kelvin = |v: Option<f64>| v.map_or_else(|| "–".to_owned(), |t| format!("{t:.2}"));
    let rows = r
        .openings
        .iter()
        .map(|o| {
            let mut row = vec![
                o.name.clone(),
                four_digits(o.flux),
                four_digits(o.speed),
                four_digits(o.pressure),
            ];
            if total {
                row.push(maybe(o.total_pressure));
            }
            if heat {
                row.push(kelvin(o.temperature.map(|t| t.mean)));
                row.push(kelvin(o.temperature.map(|t| t.spread)));
            }
            row
        })
        .collect();
    let mut notes = vec![trf(
        "What comes in less what goes out: {} % of the flow.",
        &[&format!("{:.3}", -r.imbalance + 0.0)],
    )];
    if let (true, Some(mixed), Some(out)) = (heat, r.mixed_inflow(), r.mean_outflow()) {
        notes.push(trf(
            "What comes in would be at {} K once mixed, and what goes out is at {} K.",
            &[&format!("{mixed:.2}"), &format!("{out:.2}")],
        ));
    }
    Told { heads, rows, notes }
}

pub(super) fn openings_card(
    ui: &mut egui::Ui,
    p: &Palette,
    openings: &Slot<Option<OpeningsReport>>,
) {
    let Slot::Done(Ok(Some(r))) = openings else {
        return;
    };
    let told = told(r);
    let small = |text: &str| RichText::new(text).size(font_size::SMALL).color(muted(p));
    card(ui, p, |ui| {
        ui.label(RichText::new(tr("Inlets and outlets")).strong());
        ui.add_space(space::SM);
        egui::ScrollArea::horizontal()
            .id_salt("results-openings-scroll")
            .show(ui, |ui| {
                egui::Grid::new("results-openings")
                    .num_columns(told.heads.len())
                    .spacing([space::LG, space::XS])
                    .striped(true)
                    .show(ui, |ui| {
                        for head in &told.heads {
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
            });
        ui.add_space(space::SM);
        for note in &told.notes {
            ui.label(small(note));
        }
    });
    ui.add_space(space::MD);
}

/// The same for the written report.
pub(super) fn markdown(r: &OpeningsReport) -> String {
    let told = told(r);
    let mut out = format!(
        "\n## {}\n\n| {} |\n|{}\n",
        tr("Inlets and outlets"),
        told.heads.join(" | "),
        "---|".repeat(told.heads.len())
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
    use vortia_post::{OpeningFlow, OpeningTemperature};

    #[test]
    fn what_goes_through_each_opening_is_told() {
        let opening = |name: &str, flux: f64, mean: f64, spread: f64| OpeningFlow {
            name: name.into(),
            area: 1.0e-3,
            flux,
            speed: 1.0e3 * flux,
            pressure: 0.5,
            total_pressure: Some(0.7),
            temperature: Some(OpeningTemperature {
                mean,
                min: mean,
                max: mean,
                spread,
            }),
        };
        let mut r = OpeningsReport {
            time: "10".into(),
            kinematic: true,
            openings: vec![
                opening("cold", -3.0e-3, 290.0, 0.0),
                opening("hot", -1.0e-3, 310.0, 0.0),
                opening("out", 4.0e-3, 295.0, 1.5),
            ],
            imbalance: 0.0,
        };
        let seen = told(&r);
        assert_eq!(seen.heads.len(), 7);
        assert_eq!(seen.rows[1][1], "-0.001000");
        assert_eq!(seen.rows[2][5..], ["295.00", "1.50"]);
        assert!(
            seen.notes[1].contains("295.00 K once mixed"),
            "{:?}",
            seen.notes
        );
        let text = markdown(&r);
        assert!(
            text.lines()
                .filter(|l| l.starts_with('|'))
                .all(|l| l.matches('|').count() == 8),
            "{text}"
        );
        // A cold gas: no temperature, no total pressure and a flow in kg/s.
        r.kinematic = false;
        for o in &mut r.openings {
            o.temperature = None;
            o.total_pressure = None;
        }
        let seen = told(&r);
        assert_eq!((seen.heads.len(), seen.notes.len()), (4, 1));
        assert!(seen.heads[1].contains("kg/s"));
    }
}
