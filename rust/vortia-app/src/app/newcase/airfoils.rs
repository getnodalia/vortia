//! The two airfoils of the new-case page: the incompressible one and the one near the speed of
//! sound. They share the choice of the profile and the C-grid.

use std::path::Path;

use eframe::egui::{self, DragValue, Pos2, Sense, Stroke, Ui, Vec2};
use nodalia_theme::{Palette, for_egui};
use vortia_cases::{Airfoil, AirfoilModel, GasModel, Profile, TransonicAirfoil};

use super::{count, grid, rounded, row, value};
use crate::engine_es::message;
use crate::i18n::tr;

/// The height of the drawing of the profile.
const PICTURE: f32 = 96.0;

/// Where a profile comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Source {
    #[default]
    Naca,
    Rae2822,
    File,
}

/// What a form holds of its profile besides the profile itself.
#[derive(Default)]
pub(super) struct ProfileForm {
    source: Source,
    file: String,
    problem: Option<String>,
}

impl ProfileForm {
    /// The form of the case near the speed of sound, which starts with the RAE 2822.
    pub(super) fn transonic() -> Self {
        Self {
            source: Source::Rae2822,
            ..Self::default()
        }
    }

    fn take(&mut self, foil: &mut Airfoil, read: Result<Profile, String>) {
        match read {
            Ok(profile) => {
                foil.profile = Some(profile);
                self.problem = None;
            }
            Err(e) => self.problem = Some(e),
        }
    }

    fn ui(&mut self, ui: &mut Ui, p: &Palette, foil: &mut Airfoil) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Profile"));
            for (source, title) in [
                (Source::Naca, tr("NACA profile")),
                (Source::Rae2822, "RAE 2822"),
                (Source::File, tr("From a file")),
            ] {
                if ui.selectable_label(self.source == source, title).clicked()
                    && self.source != source
                {
                    self.source = source;
                    self.problem = None;
                    foil.profile = None;
                    match source {
                        Source::Rae2822 => {
                            self.take(foil, Profile::rae_2822().map_err(|e| e.to_string()));
                        }
                        Source::File if !self.file.trim().is_empty() => self.read(foil),
                        _ => {}
                    }
                }
            }
        });
        if self.source == Source::File {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.file)
                        .frame(crate::app::field(ui))
                        .hint_text(tr("A .dat file with the coordinates of the profile"))
                        .desired_width(320.0),
                );
                if ui.button(tr("Read file")).clicked() {
                    self.read(foil);
                }
                if let Some(profile) = &foil.profile {
                    ui.label(&profile.name);
                }
            });
        }
        if let Some(problem) = &self.problem {
            ui.colored_label(ui.visuals().error_fg_color, message(problem));
        }
        if self.source != Source::File || foil.profile.is_some() {
            outline(ui, p, foil);
        }
    }

    fn read(&mut self, foil: &mut Airfoil) {
        foil.profile = None;
        let read = Profile::read(Path::new(self.file.trim())).map_err(|e| e.to_string());
        self.take(foil, read);
    }

    /// Why the case cannot be made yet.
    pub(super) fn missing(&self, foil: &Airfoil) -> Option<String> {
        (self.source == Source::File && foil.profile.is_none()).then(|| {
            self.problem
                .clone()
                .unwrap_or_else(|| tr("Read the file of the profile first").to_owned())
        })
    }

    fn naca_row(&self, ui: &mut Ui, foil: &mut Airfoil) {
        if self.source == Source::Naca {
            row(ui, tr("NACA profile"), |ui| {
                ui.add(
                    DragValue::new(&mut foil.naca)
                        .speed(0.2)
                        .range(1..=9999)
                        .custom_formatter(|v, _| format!("{v:04.0}")),
                );
            });
        }
    }
}

/// The profile at its angle in the stream, which comes from the left.
fn outline(ui: &mut Ui, p: &Palette, foil: &Airfoil) {
    let Ok((upper, lower)) = foil.surfaces() else {
        return;
    };
    let width = ui.available_width().min(420.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, PICTURE), Sense::hover());
    let (sin, cos) = foil.alpha.to_radians().sin_cos();
    // Turned about the middle of the chord, and small enough to fit upright.
    let turned = |x: f64, y: f64| (x - 0.5).mul_add(cos, y * sin);
    let raised = |x: f64, y: f64| y.mul_add(cos, -(x - 0.5) * sin);
    let points: Vec<(f64, f64)> = upper
        .iter()
        .chain(lower.iter().rev())
        .map(|&(x, y)| (turned(x, y), raised(x, y)))
        .collect();
    let most = |of: fn(&(f64, f64)) -> f64| points.iter().map(of).fold(1.0e-3, f64::max);
    let half = (most(|q| q.0.abs()) as f32, most(|q| q.1.abs()) as f32);
    let scale = (0.46 * rect.width() / half.0).min(0.44 * rect.height() / half.1);
    let line: Vec<Pos2> = points
        .iter()
        .map(|&(x, y)| rect.center() + Vec2::new(x as f32 * scale, -(y as f32) * scale))
        .collect();
    ui.painter().add(egui::Shape::closed_line(
        line,
        Stroke::new(1.5, for_egui::color(p.accent_default)),
    ));
}

fn angle_row(ui: &mut Ui, foil: &mut Airfoil) {
    row(ui, tr("Angle of attack"), |ui| {
        ui.add(
            DragValue::new(&mut foil.alpha)
                .speed(0.1)
                .range(-45.0..=45.0)
                .suffix(" °"),
        );
    });
}

fn mesh_rows(ui: &mut Ui, foil: &mut Airfoil) {
    row(ui, tr("Distance to the far field"), |ui| {
        value(ui, &mut foil.far, tr("chords"))
    });
    row(ui, tr("Wake length"), |ui| {
        value(ui, &mut foil.wake, tr("chords"))
    });
    row(ui, tr("Cells along each surface"), |ui| {
        count(ui, &mut foil.cells_chord)
    });
    row(ui, tr("Cells to the far field"), |ui| {
        count(ui, &mut foil.cells_normal)
    });
    row(ui, tr("Cells along the wake"), |ui| {
        count(ui, &mut foil.cells_wake)
    });
}

pub(super) fn airfoil_fields(ui: &mut Ui, p: &Palette, a: &mut Airfoil, form: &mut ProfileForm) {
    ui.horizontal(|ui| {
        ui.label(tr("Turbulence model"));
        for (model, title) in [
            (AirfoilModel::SpalartAllmaras, "Spalart–Allmaras"),
            (AirfoilModel::KOmegaSst, "k-ω SST"),
        ] {
            if ui.selectable_label(a.model == model, title).clicked() {
                a.model = model;
            }
        }
    });
    form.ui(ui, p, a);
    grid(ui, "new_airfoil", |ui| {
        form.naca_row(ui, a);
        angle_row(ui, a);
        row(ui, tr("Chord"), |ui| value(ui, &mut a.chord, "m"));
        row(ui, tr("Stream speed"), |ui| value(ui, &mut a.speed, "m/s"));
        row(ui, tr("Reynolds number"), |ui| {
            value(ui, &mut a.reynolds, "")
        });
        mesh_rows(ui, a);
        row(ui, tr("First cell y+"), |ui| value(ui, &mut a.yplus, ""));
        if a.model == AirfoilModel::KOmegaSst {
            row(ui, tr("Turbulence intensity"), |ui| {
                value(ui, &mut a.intensity, "")
            });
        }
    });
}

pub(super) fn transonic_fields(
    ui: &mut Ui,
    p: &Palette,
    a: &mut TransonicAirfoil,
    form: &mut ProfileForm,
) {
    ui.label(tr("Turbulence model"));
    ui.horizontal_wrapped(|ui| {
        for (model, title) in [
            (GasModel::KOmegaSst, "k-ω SST"),
            (GasModel::SpalartAllmaras, "Spalart–Allmaras"),
            (GasModel::Inviscid, tr("No viscosity")),
        ] {
            if ui.selectable_label(a.model == model, title).clicked() {
                a.model = model;
            }
        }
    });
    form.ui(ui, p, &mut a.foil);
    let viscous = a.model != GasModel::Inviscid;
    grid(ui, "new_transonic_airfoil", |ui| {
        form.naca_row(ui, &mut a.foil);
        row(ui, tr("Mach number"), |ui| value(ui, &mut a.mach, ""));
        angle_row(ui, &mut a.foil);
        row(ui, tr("Chord"), |ui| value(ui, &mut a.foil.chord, "m"));
        row(ui, tr("Temperature"), |ui| {
            value(ui, &mut a.temperature, "K")
        });
        let stream = a.stream().ok();
        if viscous {
            row(ui, tr("Reynolds number"), |ui| {
                ui.horizontal(|ui| {
                    // Its pressure follows from it; without one, it follows from the pressure.
                    let mut given = a.reynolds.is_some();
                    if ui
                        .add(egui::Checkbox::without_text(&mut given))
                        .on_hover_text(tr("Set the pressure from the Reynolds number"))
                        .changed()
                    {
                        a.reynolds = stream.map(|s| s.reynolds).filter(|_| given);
                        if let Some(s) = stream {
                            a.pressure = s.pressure;
                        }
                    }
                    match (&mut a.reynolds, stream) {
                        (Some(re), _) => value(ui, re, ""),
                        (None, Some(s)) => {
                            ui.label(rounded(s.reynolds));
                        }
                        (None, None) => {}
                    }
                });
            });
        }
        row(ui, tr("Pressure"), |ui| match stream {
            Some(s) if viscous && a.reynolds.is_some() => {
                ui.label(format!("{} Pa", rounded(s.pressure)));
            }
            _ => value(ui, &mut a.pressure, "Pa"),
        });
        if let Some(s) = stream {
            row(ui, tr("Stream speed"), |ui| {
                ui.label(format!("{} m/s", rounded(s.speed)));
            });
        }
        mesh_rows(ui, &mut a.foil);
        if viscous {
            row(ui, tr("First cell y+"), |ui| {
                value(ui, &mut a.foil.yplus, "")
            });
            if a.model == GasModel::KOmegaSst {
                row(ui, tr("Turbulence intensity"), |ui| {
                    value(ui, &mut a.intensity, "")
                });
            }
            row(ui, tr("Turbulent viscosity over the air's"), |ui| {
                value(ui, &mut a.viscosity_ratio, "")
            });
        }
        row(ui, tr("Iterations"), |ui| {
            ui.add(
                DragValue::new(&mut a.iterations)
                    .speed(10)
                    .range(1..=1_000_000),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_that_was_not_read_stops_the_case() {
        let mut foil = Airfoil::default();
        let mut form = ProfileForm {
            source: Source::File,
            file: "/no/such/file.dat".into(),
            problem: None,
        };
        assert!(form.missing(&foil).is_some());
        form.read(&mut foil);
        assert!(form.problem.is_some() && foil.profile.is_none());

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wing.dat");
        let points: String = foil
            .surfaces()
            .map(|(up, low)| {
                up.iter()
                    .rev()
                    .chain(low.iter().skip(1))
                    .map(|(x, y)| format!("{x} {y}\n"))
                    .collect()
            })
            .unwrap();
        std::fs::write(&file, format!("My wing\n{points}")).unwrap();
        form.file = file.display().to_string();
        form.read(&mut foil);
        assert_eq!(form.problem, None);
        assert_eq!(form.missing(&foil), None);
        assert_eq!(foil.label(), "My wing");
        assert!(ProfileForm::transonic().missing(&foil).is_none());
    }
}
