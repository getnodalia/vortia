//! The airfoil card of the Results tab: its lift, drag and moment, and the pressure and friction
//! along its chord.

use eframe::egui::{self, RichText};
use nodalia_theme::{Palette, font_size, space};
use vortia_post::{AirfoilReport, Case};

use super::duct::four_digits;
use super::{Slot, card, muted, plain, plot};
use crate::i18n::{tr, trf};

/// The airfoil the case is, when it is one and it has been solved.
pub(super) fn of(case: &Case, time: &str) -> Option<AirfoilReport> {
    if time == "0" {
        return None;
    }
    case.airfoil(time).ok()
}

/// What can be drawn along the chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Along {
    #[default]
    Pressure,
    Friction,
}

impl Along {
    fn title(self) -> &'static str {
        match self {
            Along::Pressure => tr("Pressure coefficient"),
            Along::Friction => tr("Friction coefficient"),
        }
    }
}

/// The upper surface and the lower one. The pressure is drawn upside down, as in every book: the
/// suction that lifts is up.
fn along(a: &AirfoilReport, what: Along) -> [Vec<(f64, f64)>; 2] {
    let of = |upper: bool| {
        a.surface
            .iter()
            .filter(|p| p.upper == upper)
            .map(|p| match what {
                Along::Pressure => (p.x, -p.cp),
                Along::Friction => (p.x, p.cf),
            })
            .collect()
    };
    [of(true), of(false)]
}

struct Told {
    head: String,
    rows: Vec<[String; 2]>,
    notes: Vec<String>,
}

fn told(a: &AirfoilReport) -> Told {
    let s = &a.settings;
    let mut head = format!("{} · {}°", s.profile, plain(s.alpha));
    if let Some(gas) = s.gas {
        head.push_str(&format!(" · Mach {}", plain(gas.mach)));
    }
    if s.reynolds > 0.0 {
        head.push_str(&format!(" · Re {:.3e}", s.reynolds));
    } else {
        head.push_str(&format!(" · {}", tr("No viscosity")));
    }
    let coefficient = |v: f64| format!("{v:.4}");
    let mut rows = vec![
        [tr("Lift coefficient").to_owned(), coefficient(a.cl)],
        [tr("Drag coefficient").to_owned(), format!("{:.5}", a.cd)],
    ];
    if s.reynolds > 0.0 {
        rows.push([
            tr("Of which friction").to_owned(),
            format!("{:.5}", a.cd_viscous),
        ]);
    }
    rows.push([
        tr("Moment coefficient about the quarter chord").to_owned(),
        coefficient(a.cm),
    ]);
    if a.cd > 0.0 {
        rows.push([tr("Lift over drag").to_owned(), four_digits(a.cl / a.cd)]);
    }
    let mut notes = Vec::new();
    if let (Some(sonic), Some(peak)) = (s.gas.and_then(|g| g.sonic_cp()), a.suction_peak()) {
        notes.push(if peak < sonic {
            trf(
                "Where the pressure coefficient is below {} the air goes faster than sound.",
                &[&coefficient(sonic)],
            )
        } else {
            tr("The air stays slower than sound all along the profile.").to_owned()
        });
    }
    Told { head, rows, notes }
}

pub(super) fn airfoil_card(
    ui: &mut egui::Ui,
    p: &Palette,
    airfoil: &Slot<Option<AirfoilReport>>,
    what: &mut Along,
) {
    let Slot::Done(Ok(Some(a))) = airfoil else {
        return;
    };
    let told = told(a);
    let small = |text: &str| RichText::new(text).size(font_size::SMALL).color(muted(p));
    card(ui, p, |ui| {
        ui.label(RichText::new(tr("Airfoil")).strong());
        ui.label(small(&told.head));
        ui.add_space(space::SM);
        egui::Grid::new("results-airfoil")
            .num_columns(2)
            .spacing([space::LG, space::XS])
            .striped(true)
            .show(ui, |ui| {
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
            ui.label(small(tr("Along the chord")));
            for choice in [Along::Pressure, Along::Friction] {
                if choice == Along::Pressure || a.settings.reynolds > 0.0 {
                    ui.selectable_value(what, choice, choice.title());
                }
            }
        });
        if a.settings.reynolds <= 0.0 {
            *what = Along::Pressure;
        }
        if *what == Along::Pressure {
            ui.label(small(tr(
                "Drawn upside down, as is usual: the suction that lifts is up.",
            )));
        }
        plot(ui, p, &along(a, *what), &|x| {
            trf("{} % of the chord", &[&plain((1000.0 * x).round() / 10.0)])
        });
    });
    ui.add_space(space::MD);
}

/// The same for the written report.
pub(super) fn markdown(a: &AirfoilReport) -> String {
    let told = told(a);
    let mut out = format!(
        "\n## {}\n\n{}\n\n| | |\n|---|---|\n",
        tr("Airfoil"),
        told.head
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
    use vortia_post::{AirfoilSettings, GasStream, SurfacePoint};

    fn report(mach: f64, reynolds: f64) -> AirfoilReport {
        let point = |x, cp, upper| SurfacePoint {
            x,
            y: 0.0,
            cp,
            cf: 0.003,
            upper,
        };
        AirfoilReport {
            time: "100".into(),
            settings: AirfoilSettings {
                profile: "RAE 2822".into(),
                alpha: 2.79,
                chord: 1.0,
                depth: 0.1,
                speed: 250.0,
                reynolds,
                gas: Some(GasStream {
                    mach,
                    pressure: 4.0e4,
                    density: 0.47,
                }),
            },
            cl: 0.78,
            cd: 0.0167,
            cm: -0.0866,
            cd_pressure: 0.0118,
            cd_viscous: 0.0049,
            surface: vec![point(0.1, -1.2, true), point(0.1, -0.2, false)],
        }
    }

    #[test]
    fn an_airfoil_says_its_forces_and_where_it_is_supersonic() {
        let a = report(0.73, 6.5e6);
        let seen = told(&a);
        assert_eq!(seen.head, "RAE 2822 · 2.79° · Mach 0.73 · Re 6.500e6");
        assert_eq!(seen.rows.len(), 5);
        assert_eq!(seen.rows[0][1], "0.7800");
        assert!(seen.notes[0].contains("-0.6621"), "{:?}", seen.notes);
        // The textbook value at Mach 0.8.
        let sonic = report(0.8, 0.0).settings.gas.unwrap().sonic_cp().unwrap();
        assert!((sonic + 0.4346).abs() < 1.0e-4, "{sonic}");
        assert!(told(&report(0.3, 6.5e6)).notes[0].contains("slower"));
        let still = told(&report(0.8, 0.0));
        assert_eq!(still.rows.len(), 4);
        assert!(still.head.ends_with("No viscosity"));
        assert_eq!(
            along(&a, Along::Pressure),
            [vec![(0.1, 1.2)], vec![(0.1, 0.2)]]
        );
        assert!(markdown(&a).contains("| Lift coefficient | 0.7800 |"));
    }
}
