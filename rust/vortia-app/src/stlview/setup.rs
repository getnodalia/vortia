//! Turn the selected mesh into an independent case without modifying the archive.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui;

use super::{About, State, StlView};
use crate::i18n::tr;

pub(super) struct Setup {
    folder: String,
    inlet: String,
    outlet: String,
    velocity: [f64; 3],
    viscosity: String,
    scale: String,
    error: Option<String>,
    task: Option<Receiver<Result<PathBuf, String>>>,
}

impl Setup {
    fn new(source: &Path) -> Self {
        Self {
            folder: source.with_extension("vortia").display().to_string(),
            inlet: String::new(),
            outlet: String::new(),
            velocity: [1.0, 0.0, 0.0],
            viscosity: "0.000015".into(),
            scale: "1".into(),
            error: None,
            task: None,
        }
    }

    fn start(&mut self, file: PathBuf, ctx: egui::Context) {
        let positive = |s: &str| {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x > 0.0)
        };
        let (Some(nu), Some(scale)) = (positive(&self.viscosity), positive(&self.scale)) else {
            self.error = Some(tr("Enter positive viscosity and scale.").into());
            return;
        };
        let dir = PathBuf::from(self.folder.trim());
        let inlet = self.inlet.clone();
        let outlet = self.outlet.clone();
        let velocity = self.velocity;
        self.error = None;
        let (tx, rx) = channel();
        self.task = Some(rx);
        std::thread::spawn(move || {
            let result = super::fluent_mesh(&file).and_then(|mut mesh| {
                for point in &mut mesh.points {
                    *point = *point * scale;
                }
                vortia_cases::create_from_mesh(&dir, mesh, &inlet, &outlet, velocity, nu)
                    .map(|_| dir)
                    .map_err(|e| e.to_string())
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

impl StlView {
    pub fn edit_mesh(&mut self, ui: &mut egui::Ui, running: bool) -> Option<PathBuf> {
        let State::Ready(loaded) = &self.state else {
            return None;
        };
        if !matches!(loaded.about, About::Case(_)) {
            return None;
        }
        let source = match &self.project {
            Some(index) => &index.entries.get(index.selected?)?.0,
            None => &self.path,
        };
        if self.setup.is_none() {
            if ui.button(tr("Create editable case")).clicked() {
                self.setup = Some(Setup::new(&self.path));
            } else {
                return None;
            }
        }
        let form = self.setup.as_mut()?;
        if let Some(task) = &form.task {
            match task.try_recv() {
                Ok(Ok(path)) => return Some(path),
                Ok(Err(message)) => form.error = Some(message),
                Err(TryRecvError::Empty) => {
                    ui.spinner();
                    return None;
                }
                Err(TryRecvError::Disconnected) => {
                    form.error = Some(tr("The file could not be read.").into());
                }
            }
            form.task = None;
        }
        ui.strong(tr("Steady incompressible flow · Laminar"));
        ui.label(tr("Only the mesh is copied. Other flow boundaries become stationary walls. Symmetry and empty patches are preserved."));
        ui.label(tr("Folder for the new case"));
        ui.text_edit_singleline(&mut form.folder);
        ui.horizontal_wrapped(|ui| {
            for (label, selected) in [
                (tr("Velocity inlet"), &mut form.inlet),
                (tr("Pressure outlet"), &mut form.outlet),
            ] {
                egui::ComboBox::from_label(label)
                    .selected_text(selected.as_str())
                    .show_ui(ui, |ui| {
                        for patch in &loaded.viewer.surface().patches {
                            if patch.faces > 0 && matches!(patch.kind.as_str(), "wall" | "patch") {
                                ui.selectable_value(selected, patch.name.clone(), &patch.name);
                            }
                        }
                    });
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Inlet velocity (m/s)"));
            for (axis, value) in ["X ", "Y ", "Z "].into_iter().zip(&mut form.velocity) {
                ui.add(egui::DragValue::new(value).speed(0.01).prefix(axis));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Kinematic viscosity"));
            ui.add(egui::TextEdit::singleline(&mut form.viscosity).desired_width(90.0));
            ui.label("m²/s");
            ui.label(tr("Scale of the file"));
            ui.add(egui::TextEdit::singleline(&mut form.scale).desired_width(72.0));
            ui.label(tr("Metres per mesh unit"));
        });
        let ready = !running
            && !form.inlet.is_empty()
            && !form.outlet.is_empty()
            && form.inlet != form.outlet
            && !form.folder.trim().is_empty();
        let mut close = false;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(ready, egui::Button::new(tr("Create case")))
                .clicked()
            {
                form.start(source.clone(), ui.ctx().clone());
            }
            close = ui.button(tr("Close")).clicked();
        });
        if running {
            ui.label(tr(
                "Stop the current run and wait for it to finish before opening another case.",
            ));
        }
        if let Some(error) = &form.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if close {
            self.setup = None;
        }
        None
    }
}
