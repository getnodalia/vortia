//! Turn the selected mesh into an independent case without modifying the archive.
mod archive;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui;
use vortia_cases::{MeshModel, Physics};

use super::{About, State, StlView};
use crate::i18n::tr;

pub(super) struct Setup {
    folder: String,
    project: Option<PathBuf>,
    backup: bool,
    assignments: BTreeMap<String, String>,
    inlet: String,
    outlet: String,
    velocity: [f64; 3],
    physics: Physics,
    intensity: String,
    viscosity: String,
    scale: String,
    depth: Option<String>,
    error: Option<String>,
    task: Option<Receiver<Result<PathBuf, String>>>,
}

fn target(
    name: &str,
    kind: &str,
    inlet: &str,
    outlet: &str,
    assignments: &BTreeMap<String, String>,
) -> Option<&'static str> {
    match kind {
        "empty" => Some("empty"),
        "symmetry" | "symmetryPlane" => Some("symmetryPlane"),
        "patch" | "wall" if name == inlet => Some("velocityInlet"),
        "patch" | "wall" if name == outlet => Some("pressureOutlet"),
        "patch" | "wall" => match assignments.get(name).map(String::as_str) {
            Some("wall") => Some("wall"),
            Some("symmetryPlane") => Some("symmetryPlane"),
            _ if kind == "wall" => Some("wall"),
            _ => None,
        },
        _ => None,
    }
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
            project: source
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wbpj"))
                .then(|| source.to_path_buf()),
            backup: false,
            assignments: BTreeMap::new(),
            folder: source.with_extension("vortia").display().to_string(),
            inlet: named("inlet"),
            outlet: named("outlet"),
            depth: planar.then(String::new),
            velocity: [1.0, 0.0, 0.0],
            physics: Physics::Laminar,
            intensity: "1".into(),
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
        let viscosity = if self.physics == Physics::Potential {
            Some(1.5e-5)
        } else {
            positive(&self.viscosity)
        };
        let (Some(nu), Some(scale)) = (viscosity, positive(&self.scale)) else {
            self.error = Some(tr("Enter positive viscosity and scale.").into());
            return;
        };
        let model = match self.physics {
            Physics::Laminar => MeshModel::Laminar,
            Physics::Potential => MeshModel::Potential,
            Physics::Rans => {
                let Some(percent) = positive(&self.intensity).filter(|v| *v < 100.0) else {
                    self.error =
                        Some(tr("Enter a turbulence intensity above 0 and below 100 %.").into());
                    return;
                };
                if self.velocity == [0.0; 3] {
                    self.error = Some(tr("SST requires nonzero inlet velocity.").into());
                    return;
                }
                MeshModel::Sst {
                    intensity: percent / 100.0,
                }
            }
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
        let assignments = self.assignments.clone();
        let project = self.project.clone();
        let backup = self.backup;
        self.error = None;
        let (tx, rx) = channel();
        self.task = Some(rx);
        std::thread::spawn(move || {
            let result = (|| -> Result<PathBuf, String> {
                let io_error = |e: std::io::Error| e.to_string();
                let parent = dir
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                if dir.try_exists().map_err(io_error)? {
                    return Err(tr("Choose a new folder for the case.").into());
                }
                let stage = tempfile::tempdir_in(parent).map_err(io_error)?;
                let input = if let Some(project) = project.as_ref().filter(|_| backup) {
                    let archive_dir = stage.path().join("Workbench");
                    std::fs::create_dir(&archive_dir).map_err(io_error)?;
                    archive::snapshot(project, &archive_dir).map_err(io_error)?;
                    let root = project.parent().unwrap_or(Path::new("."));
                    let relative = file.strip_prefix(root).map_err(|e| e.to_string())?;
                    if relative
                        .components()
                        .any(|c| !matches!(c, std::path::Component::Normal(_)))
                    {
                        return Err(tr("Invalid source path.").into());
                    }
                    archive_dir.join(relative)
                } else {
                    file.clone()
                };
                let mut mesh = super::scaled_mesh(&input, scale, thickness)?;
                let mut report = format!(
                    "Vortia | mesh import only\nFluent settings and results are not applied.\nsource={:?}\nmodel={model:?}\nvelocity_m_s={velocity:?}\nnu_m2_s={nu}\nscale={scale}\ndepth_m={:?}\nworkbench_backup={}\n\nname\tsource_kind\tnative_role\tfaces\n",
                    file.file_name(),
                    thickness.map(|t| t * scale),
                    backup
                );
                for patch in &mut mesh.patches {
                    let role = target(&patch.name, &patch.kind, &inlet, &outlet, &assignments)
                        .ok_or_else(|| {
                            format!(
                                "{} · {}",
                                patch.name,
                                tr("Assign a boundary type before creating the case.")
                            )
                        })?;
                    report.push_str(&format!(
                        "{}\t{}\t{}\t{}\n",
                        patch.name, patch.kind, role, patch.n_faces
                    ));
                    if matches!(role, "wall" | "symmetryPlane") {
                        patch.kind = role.into();
                    }
                }
                std::fs::write(stage.path().join("import.txt"), report).map_err(io_error)?;
                let native = stage.path().join("native");
                vortia_cases::create_mesh_case(&native, mesh, &inlet, &outlet, velocity, nu, model)
                    .map_err(|e| e.to_string())?;
                // Reserve the destination without replacing a pre-existing case.
                std::fs::create_dir(&dir).map_err(io_error)?;
                for entry in std::fs::read_dir(&native).map_err(io_error)? {
                    let entry = entry.map_err(io_error)?;
                    std::fs::rename(entry.path(), dir.join(entry.file_name())).map_err(io_error)?;
                }
                for name in ["import.txt", "Workbench"] {
                    let path = stage.path().join(name);
                    if path.try_exists().map_err(io_error)? {
                        std::fs::rename(path, dir.join(name)).map_err(io_error)?;
                    }
                }
                Ok(dir)
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

/// Only offer a shortcut from inside an archived project, never from an unrelated
/// neighbour with a similar name. The user still chooses whether to open it.
fn containing_case(project: &Path) -> Option<&Path> {
    let archive = project.parent()?;
    if archive.file_name()? != "Workbench" || !project.extension()?.eq_ignore_ascii_case("wbpj") {
        return None;
    }
    let case = archive.parent()?;
    [
        "import.txt",
        "0/U",
        "0/p",
        "constant/polyMesh/boundary",
        "system/controlDict",
    ]
    .iter()
    .all(|path| case.join(path).is_file())
    .then_some(case)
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
            if let Some(case) = containing_case(&self.path) {
                ui.label(tr("This is an archived project. Reopen the enclosing native case to keep its saved settings and results."));
                ui.label(case.display().to_string());
                if ui
                    .add_enabled(!running, egui::Button::new(tr("Reopen saved native case")))
                    .clicked()
                {
                    return Some(case.to_path_buf());
                }
            }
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
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr("Steady incompressible flow"));
            ui.selectable_value(&mut form.physics, Physics::Laminar, tr("Laminar"));
            ui.selectable_value(&mut form.physics, Physics::Potential, tr("Potential flow"));
            ui.selectable_value(&mut form.physics, Physics::Rans, "RANS · k-ω SST");
        });
        match form.physics {
            Physics::Rans => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Turbulence intensity"));
                    ui.add(
                        egui::TextEdit::singleline(&mut form.intensity)
                            .frame(crate::app::field(ui))
                            .desired_width(68.0),
                    );
                    ui.label("%");
                    ui.label(tr("Wall functions · Inlet eddy viscosity ratio 10"));
                });
            }
            Physics::Potential => {
                ui.label(tr("Inviscid model for comparing velocities. No boundary layer or drag prediction."));
            }
            Physics::Laminar => {}
        }
        ui.label(tr(
            "New case from mesh only. Fluent materials, settings and results are not applied.",
        ));
        if form.project.is_some() {
            ui.checkbox(
                &mut form.backup,
                tr("Include a verified copy of the Workbench project and its entire _files folder"),
            );
        }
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
        let mut complete = true;
        ui.label(tr("Boundary review · imported type → native role"));
        egui::ScrollArea::vertical()
            .id_salt("boundary-review")
            .max_height(136.0)
            .show(ui, |ui| {
                for p in &loaded.viewer.surface().patches {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{} · {} →", p.name, p.kind));
                        if matches!(p.kind.as_str(), "patch" | "wall")
                            && p.name != form.inlet
                            && p.name != form.outlet
                        {
                            let choice =
                                form.assignments.entry(p.name.clone()).or_insert_with(|| {
                                    if p.kind == "wall" {
                                        "wall".into()
                                    } else {
                                        String::new()
                                    }
                                });
                            ui.selectable_value(choice, "wall".into(), tr("Wall"));
                            ui.selectable_value(
                                choice,
                                "symmetryPlane".into(),
                                tr("Plane of symmetry"),
                            );
                        } else {
                            ui.label(
                                match target(
                                    &p.name,
                                    &p.kind,
                                    &form.inlet,
                                    &form.outlet,
                                    &form.assignments,
                                ) {
                                    Some("velocityInlet") => tr("Velocity inlet"),
                                    Some("pressureOutlet") => tr("Pressure outlet"),
                                    Some("symmetryPlane") => tr("Plane of symmetry"),
                                    Some("empty") => "empty",
                                    _ => tr("Unsupported boundary"),
                                },
                            );
                        }
                        complete &= target(
                            &p.name,
                            &p.kind,
                            &form.inlet,
                            &form.outlet,
                            &form.assignments,
                        )
                        .is_some();
                    });
                }
            });
        if !complete {
            ui.label(tr("Assign a boundary type before creating the case."));
            if ui
                .button(tr("Set unassigned flow boundaries to walls"))
                .clicked()
            {
                for p in &loaded.viewer.surface().patches {
                    if p.kind == "patch"
                        && target(
                            &p.name,
                            &p.kind,
                            &form.inlet,
                            &form.outlet,
                            &form.assignments,
                        )
                        .is_none()
                    {
                        form.assignments.insert(p.name.clone(), "wall".into());
                    }
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Inlet velocity (m/s)"));
            for (axis, value) in ["X ", "Y ", "Z "].into_iter().zip(&mut form.velocity) {
                ui.add(egui::DragValue::new(value).speed(0.01).prefix(axis));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(form.physics != Physics::Potential, |ui| {
                ui.label(tr("Kinematic viscosity"));
                ui.add(
                    egui::TextEdit::singleline(&mut form.viscosity)
                        .frame(crate::app::field(ui))
                        .desired_width(90.0),
                );
                ui.label("m²/s");
            });
            ui.label(tr("Scale of the file"));
            ui.add(
                egui::TextEdit::singleline(&mut form.scale)
                    .frame(crate::app::field(ui))
                    .desired_width(72.0),
            );
            ui.label(tr("Metres per mesh unit"));
        });
        if let Some(depth) = &mut form.depth {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("2D depth (m)"));
                ui.add(
                    egui::TextEdit::singleline(depth)
                        .frame(crate::app::field(ui))
                        .desired_width(90.0),
                );
                ui.label(tr(
                    "Required for volumes and flow rates. Use 1 for unit depth.",
                ));
            });
        }
        let ready = complete
            && !running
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
    fn ambiguous_boundaries_require_explicit_roles() {
        let mut assignments = BTreeMap::new();
        let role =
            |kind: &str, a: &BTreeMap<String, String>| target("side", kind, "left", "right", a);
        assert_eq!(role("patch", &assignments), None);
        assert_eq!(role("wall", &assignments), Some("wall"));
        assignments.insert("side".into(), "symmetryPlane".into());
        assert_eq!(role("patch", &assignments), Some("symmetryPlane"));
        assert_eq!(role("empty", &assignments), Some("empty"));
        assert_eq!(role("unknown", &assignments), None);
        assert_eq!(
            target("side", "patch", "side", "right", &assignments),
            Some("velocityInlet")
        );
    }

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
        setup.start(path.clone(), ctx.clone());
        let dir = setup.task.take().unwrap().recv().unwrap().unwrap();
        let result = RawPolyMesh::read_case(&dir).unwrap();
        assert_eq!(result.points.len(), raw.points.len());
        for point in result.points {
            assert!((point.z.abs() - 0.005).abs() < 1e-12);
        }

        let mut sst = Setup::new(&path, &surface);
        sst.folder = root.path().join("sst").display().to_string();
        sst.physics = Physics::Rans;
        sst.depth = Some("0,01".into());
        for bad in ["0", "-1", "NaN", "100"] {
            sst.intensity = bad.into();
            sst.start(path.clone(), ctx.clone());
            assert!(sst.error.is_some() && sst.task.is_none());
        }
        sst.intensity = "1,5".into();
        let project = root.path().join("Class.wbpj");
        let files = root.path().join("Class_files");
        std::fs::create_dir(&files).unwrap();
        std::fs::write(&project, b"index").unwrap();
        let input = files.join("channel.msh");
        std::fs::copy(&path, &input).unwrap();
        sst.project = Some(project);
        sst.backup = true;
        sst.start(input, ctx);
        let case = sst.task.take().unwrap().recv().unwrap().unwrap();
        assert_eq!(
            std::fs::read(case.join("Workbench/Class_files/channel.msh")).unwrap(),
            std::fs::read(&path).unwrap()
        );
        let embedded = case.join("Workbench/Class.wbpj");
        assert_eq!(containing_case(&embedded), Some(case.as_path()));
        assert!(containing_case(&root.path().join("Class.wbpj")).is_none());
        let report = std::fs::read_to_string(case.join("import.txt")).unwrap();
        assert!(
            report.contains("velocityInlet")
                && report.contains("pressureOutlet")
                && report.contains("workbench_backup=true")
        );
        let marker = case.join("import.txt");
        std::fs::rename(&marker, case.join("record.txt")).unwrap();
        assert!(containing_case(&embedded).is_none());
        std::fs::rename(case.join("record.txt"), &marker).unwrap();
        for field in ["0/k", "0/nut", "0/omega"] {
            let text = std::fs::read_to_string(case.join(field)).unwrap();
            assert!(text.contains("frontAndBackPlanes"));
            assert!(text.contains("empty;"));
        }
    }
}
