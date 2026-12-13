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
    depth: Option<String>,
    error: Option<String>,
    task: Option<Receiver<Result<PathBuf, String>>>,
}

impl Setup {
    fn new(source: &Path, surface: &crate::surface::Surface) -> Self {
        let named = |name: &str| {
            surface
                .patches
                .iter()
                .find(|p| p.kind == "patch" && p.faces > 0 && p.name.eq_ignore_ascii_case(name))
                .map(|p| p.name.clone())
                .unwrap_or_default()
        };
        let planar = surface
            .patches
            .iter()
            .any(|p| p.name == "frontAndBackPlanes" && p.kind == "empty");
        Self {
            folder: source.with_extension("vortia").display().to_string(),
            inlet: named("inlet"),
            outlet: named("outlet"),
            depth: planar.then(String::new),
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
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x > 0.0)
        };
        let (Some(nu), Some(scale)) = (positive(&self.viscosity), positive(&self.scale)) else {
            self.error = Some(tr("Enter positive viscosity and scale.").into());
            return;
        };
        // The reader extrudes in file units before applying the length scale.
        let mut thickness = None;
        if let Some(depth) = &self.depth {
            thickness = positive(depth)
                .map(|metres| metres / scale)
                .filter(|t| t.is_finite() && *t > 0.0);
            if thickness.is_none() {
                self.error = Some(tr("Enter a positive 2D depth in metres.").into());
                return;
            }
        }
        let dir = PathBuf::from(self.folder.trim());
        let inlet = self.inlet.clone();
        let outlet = self.outlet.clone();
        let velocity = self.velocity;
        self.error = None;
        let (tx, rx) = channel();
        self.task = Some(rx);
        std::thread::spawn(move || {
            let result = super::scaled_mesh(&file, scale, thickness).and_then(|mesh| {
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
                self.setup = Some(Setup::new(&self.path, loaded.viewer.surface()));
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
        if let Some(depth) = &mut form.depth {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("2D depth (m)"));
                ui.add(egui::TextEdit::singleline(depth).desired_width(90.0));
                ui.label(tr(
                    "Required for volumes and flow rates. Use 1 for unit depth.",
                ));
            });
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_cases::{Channel, Geometry};
    use vortia_foamfile::RawPolyMesh;
    use vortia_mesh::fluent_write;

    #[test]
    fn planar_depth_is_physical_and_independent_of_xy_scale() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("source");
        vortia_cases::create(&original, &Geometry::Channel(Channel::default())).unwrap();
        let raw = RawPolyMesh::read_case(&original).unwrap();
        let msh = fluent_write::foam_to_fluent(&raw, &Default::default()).unwrap();
        let path = root.path().join("channel.msh");
        std::fs::write(&path, msh.text).unwrap();
        let (_, surface) = super::super::load(&path).unwrap();
        let mut setup = Setup::new(&path, &surface);
        assert_eq!(setup.depth.as_deref(), Some(""));
        let ctx = egui::Context::default();
        for bad in ["", "-1", "NaN", "0"] {
            setup.depth = Some(bad.into());
            setup.start(path.clone(), ctx.clone());
            assert!(setup.error.is_some() && setup.task.is_none());
            assert!(!path.with_extension("vortia").exists());
        }
        setup.scale = "0,001".into();
        setup.depth = Some("0,01".into());
        setup.start(path, ctx);
        let dir = setup.task.take().unwrap().recv().unwrap().unwrap();
        let result = RawPolyMesh::read_case(&dir).unwrap();
        assert_eq!(result.points.len(), raw.points.len());
        for point in result.points {
            assert!((point.z.abs() - 0.005).abs() < 1e-12);
        }
    }
}
