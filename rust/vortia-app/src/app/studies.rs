// SPDX-License-Identifier: GPL-3.0-or-later
//! The studies of the structures, heat, stress and solids modules: what each one can start from,
//! and opening and saving their files.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Context};
use nodalia_theme::engineering::Look;
use vortia_sketch::Sketch;

use super::module_start::{self, Module, New, Pick};
use super::recent_thumbs::Recent;
use super::{VortiaApp, newcase};
use crate::drawn_plate::{Draft, Start};
use crate::i18n::{tr, trf};
use crate::project::{self, Study};
use crate::region_editor::RegionEditor;
use newcase::Cad;

/// The four outlines a plate or a piece can start from, in the order of [`Start::ALL`].
const OUTLINES: [New; 4] = [
    New {
        name: "Rectangle",
        detail: "Start from a rectangle and change its sides",
    },
    New {
        name: "Rectangle with a hole",
        detail: "A plate with a round hole",
    },
    New {
        name: "L shape",
        detail: "A corner piece",
    },
    New {
        name: "Blank drawing",
        detail: "Draw the outline line by line",
    },
];

const FRAMES: [New; 2] = [
    New {
        name: "Plane model",
        detail: "Beams, frames and trusses in a plane",
    },
    New {
        name: "Space model",
        detail: "Frames in three dimensions",
    },
];

fn files<'a>(recent: &'a [Recent], extensions: &[&str]) -> Vec<&'a Recent> {
    recent
        .iter()
        .filter(|r| {
            r.path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
        })
        .collect()
}

type Chosen = Option<(&'static str, Pick)>;

/// The physics a drawing can be studied in.
pub(super) const PHYSICS: [(&str, &str); 4] = [
    ("fluids", "Fluids"),
    ("heat", "Heat"),
    ("stress", "Stress"),
    ("solids", "Solids"),
];

/// The "Study in…" menu of a drawing made in `module`. Returns where it was asked to go.
pub(super) fn study_menu(ui: &mut egui::Ui, module: &str) -> Option<&'static str> {
    let mut to = None;
    egui::ComboBox::from_id_salt(("vortia_study_in", module))
        .selected_text(tr("Study in…"))
        .width(140.0)
        .show_ui(ui, |ui| {
            for (id, name) in PHYSICS {
                if id != module && ui.selectable_label(false, tr(name)).clicked() {
                    to = Some(id);
                }
            }
        });
    to
}

pub(super) fn structures(
    ui: &mut egui::Ui,
    look: &Look,
    recent: &[Recent],
    path: &mut String,
    notice: Option<&str>,
) -> Chosen {
    let examples: Vec<_> = vortia_struct::examples::ALL
        .iter()
        .chain(vortia_struct::examples::SPACE.iter())
        .map(|e| (e.id, e.title, e.title))
        .collect();
    let module = Module {
        icon: "chart",
        name: tr("Structures"),
        detail: tr("Beams, frames, trusses and their diagrams"),
        starts: &FRAMES,
        examples: &examples,
    };
    let recent = files(recent, crate::openfile::STRUCTURE);
    module_start::page(ui, look, &module, &recent, path, notice).map(|p| ("structures", p))
}

macro_rules! plate_module {
    ($fn:ident, $id:literal, $examples:path, $icon:literal, $name:literal, $detail:literal) => {
        pub(super) fn $fn(
            ui: &mut egui::Ui,
            look: &Look,
            recent: &[Recent],
            path: &mut String,
            notice: Option<&str>,
        ) -> Chosen {
            let examples: Vec<_> = $examples
                .iter()
                .map(|e| (e.id, e.title, e.detail))
                .collect();
            let module = Module {
                icon: $icon,
                name: tr($name),
                detail: tr($detail),
                starts: &OUTLINES,
                examples: &examples,
            };
            let recent = files(recent, &[project::extension($id)]);
            module_start::page(ui, look, &module, &recent, path, notice).map(|p| ($id, p))
        }
    };
}

plate_module!(
    heat,
    "heat",
    crate::heat::EXAMPLES,
    "temperature",
    "Heat",
    "Conduction in a plate, steady or in time"
);
plate_module!(
    stress,
    "stress",
    crate::stress::EXAMPLES,
    "stretch",
    "Stress",
    "Stress and deformation in a plate"
);
plate_module!(
    solids,
    "solids",
    crate::solids::EXAMPLES,
    "cube",
    "Solids",
    "Stress and deformation in a solid"
);

fn heat_drawing(page: &crate::heat::Heat) -> Option<&Sketch> {
    page.setup.drawn.as_ref()
}

fn stress_drawing(page: &crate::stress::Stress) -> Option<&Sketch> {
    page.setup.drawn.as_ref()
}

fn solids_drawing(page: &crate::solids::Solids) -> Option<&Sketch> {
    page.setup.piece.as_ref().map(|p| &p.sketch)
}

impl VortiaApp {
    /// Does what was chosen on a module's list of studies.
    pub(super) fn module_pick(&mut self, ctx: &Context, (module, pick): (&'static str, Pick)) {
        self.notice = None;
        match pick {
            Pick::Close => match module {
                "structures" => self.structures = None,
                "heat" => self.heat = None,
                "stress" => self.stress = None,
                _ => self.solids = None,
            },
            Pick::Browse => self.picker = Some(false),
            Pick::Open(path) => self.open_path(ctx, &path),
            Pick::Example(id) => match module {
                "structures" => self.show_structures(id),
                "heat" => self.show_heat(id),
                "stress" => self.show_stress(id),
                _ => self.show_solids(id),
            },
            Pick::New(i) => {
                let start = Start::ALL.get(i).copied().unwrap_or(Start::Blank);
                if let Some(page) = &mut self.structures {
                    page.new_blank(i == 1);
                }
                if let Some(page) = &mut self.heat {
                    page.draw_own(start);
                }
                if let Some(page) = &mut self.stress {
                    page.draw_own(start);
                }
                if let Some(page) = &mut self.solids {
                    page.draw_own(start);
                }
            }
        }
    }

    /// A CAD drawing of its own, to be studied wherever it is then sent.
    pub(super) fn new_drawing(&mut self) {
        let mut form = newcase::NewCase::new(&newcase::NewCase::default_base());
        form.draw(Cad::Free, RegionEditor::solid(Start::Blank.sketch()));
        self.notice = None;
        self.new_case = Some(form);
    }

    /// Opens the CAD editor, the same for every module, on the study that asked for it, and
    /// brings the drawing back once the editor is left.
    pub(super) fn open_cad(&mut self) {
        let asked = |draft: Option<&mut Draft>| {
            let draft = draft.filter(|d| d.editing)?;
            draft.editing = false;
            Some(draft.editor.clone())
        };
        let wanted = asked(self.heat.as_mut().and_then(|p| p.draft.as_mut()))
            .map(|e| ("heat", e))
            .or_else(|| {
                asked(self.stress.as_mut().and_then(|p| p.draft.as_mut())).map(|e| ("stress", e))
            })
            .or_else(|| {
                asked(self.solids.as_mut().and_then(|p| p.draft.as_mut())).map(|e| ("solids", e))
            });
        if let Some((module, editor)) = wanted {
            let mut form = newcase::NewCase::new(&newcase::NewCase::default_base());
            form.draw(Cad::Study(module), editor);
            self.new_case = Some(form);
        }
        let Some((cad, editor, keep)) = self.new_case.as_ref().and_then(|f| f.leaving()) else {
            return;
        };
        let editor = editor.clone();
        self.new_case = None;
        let Cad::Study(module) = cad else {
            return;
        };
        // An outline that never closed leaves the page nothing to study: back to its list.
        let closed =
            |sketch: Option<&Sketch>| sketch.is_some_and(|s| crate::drawn_plate::loops(s).is_ok());
        macro_rules! back {
            ($page:expr, $had:expr) => {
                if let Some(page) = &mut $page {
                    if keep && let Some(draft) = &mut page.draft {
                        draft.editor = editor.clone();
                    }
                    if !(keep && closed(Some(editor.sketch())) || closed($had(page))) {
                        page.draft = None;
                        page.start = true;
                    }
                }
            };
        }
        match module {
            "heat" => back!(self.heat, heat_drawing),
            "stress" => back!(self.stress, stress_drawing),
            _ => back!(self.solids, solids_drawing),
        }
    }

    /// Takes the drawing of the page that asked for it to the physics chosen.
    pub(super) fn send_sketches(&mut self) {
        let from_heat = self.heat.as_mut().and_then(|p| {
            let to = p.send.take()?;
            Some((to, p.setup.drawn.clone()?))
        });
        let from_stress = self.stress.as_mut().and_then(|p| {
            let to = p.send.take()?;
            Some((to, p.setup.drawn.clone()?))
        });
        let from_solids = self.solids.as_mut().and_then(|p| {
            let to = p.send.take()?;
            Some((to, p.setup.piece.as_ref()?.sketch.clone()))
        });
        let from_fluids = self.new_case.as_mut().and_then(|f| f.send_sketch());
        if let Some((to, sketch)) = from_heat.or(from_stress).or(from_solids).or(from_fluids) {
            self.study_sketch(to, &sketch);
        }
    }

    /// Opens `module` on a study of `sketch`.
    pub(super) fn study_sketch(&mut self, module: &str, sketch: &Sketch) {
        self.home = true;
        self.notice = None;
        self.structures = None;
        self.heat = None;
        self.stress = None;
        self.solids = None;
        self.tools = None;
        self.new_case = None;
        self.stl = None;
        match module {
            "heat" => {
                let mut page = crate::heat::Heat::new("");
                page.study_sketch(sketch);
                self.heat = Some(page);
            }
            "stress" => {
                let mut page = crate::stress::Stress::new("");
                page.study_sketch(sketch);
                self.stress = Some(page);
            }
            "solids" => {
                let mut page = crate::solids::Solids::new("");
                page.study_sketch(sketch);
                self.solids = Some(page);
            }
            _ => {
                let mut form = newcase::NewCase::new(&newcase::NewCase::default_base());
                form.study_sketch(sketch);
                self.new_case = Some(form);
            }
        }
    }

    /// Writes the study of the page whose Save button was pressed.
    pub(super) fn save_studies(&mut self) {
        let asked = |flag: Option<&mut bool>| flag.is_some_and(std::mem::take);
        let (study, known) = if asked(self.heat.as_mut().map(|p| &mut p.save_asked)) {
            let Some(page) = &self.heat else { return };
            (Study::Heat(page.setup.clone()), page.file.clone())
        } else if asked(self.stress.as_mut().map(|p| &mut p.save_asked)) {
            let Some(page) = &self.stress else { return };
            (Study::Stress(page.setup.clone()), page.file.clone())
        } else if asked(self.solids.as_mut().map(|p| &mut p.save_asked)) {
            let Some(page) = &self.solids else { return };
            (Study::Solids(page.setup.clone()), page.file.clone())
        } else {
            return;
        };
        let module = study.module();
        let path = match known {
            Some(path) => path,
            None => {
                let name = format!("{}.{}", tr("Study"), project::extension(module));
                match crate::openfile::pick_save(&name) {
                    Ok(Some(path)) => path.with_extension(project::extension(module)),
                    Ok(None) => return,
                    Err(()) => {
                        self.notice = Some(tr("File picker unavailable.").to_owned());
                        return;
                    }
                }
            }
        };
        let drawing = match &study {
            Study::Heat(s) => s.drawn.as_ref(),
            Study::Stress(s) => s.drawn.as_ref(),
            Study::Solids(s) => s.piece.as_ref().map(|p| &p.sketch),
        };
        if let Err(message) = study.save(&path) {
            self.notice = Some(trf("The study was not saved: {}", &[&message]));
            return;
        }
        // The piece is kept as a DXF beside the study, under a name of its own
        // (`bracket.vheat.dxf`) so that no other drawing is written over.
        if let Some(sketch) = drawing {
            let beside = path.with_extension(format!("{}.dxf", project::extension(module)));
            if let Err(e) = vortia_foamfile::write::atomic(&beside, sketch.to_dxf().as_bytes()) {
                self.notice = Some(trf(
                    "The study was saved, but not its DXF: {}",
                    &[&e.to_string()],
                ));
            }
        }
        match &study {
            Study::Heat(_) => {
                if let Some(page) = &mut self.heat {
                    page.file = Some(path.clone());
                }
            }
            Study::Stress(_) => {
                if let Some(page) = &mut self.stress {
                    page.file = Some(path.clone());
                }
            }
            Study::Solids(_) => {
                if let Some(page) = &mut self.solids {
                    page.file = Some(path.clone());
                }
            }
        }
        self.prefs.remember(&path);
        self.save_prefs();
    }

    /// Opens a study file on the page of its module.
    pub(super) fn open_study(&mut self, path: &Path) {
        self.home = true;
        let study = match Study::load(path) {
            Ok(study) => study,
            Err(message) => {
                self.notice = Some(trf("The study did not open: {}", &[&message]));
                return;
            }
        };
        self.show_study(study, Some(path.to_path_buf()));
        self.prefs.remember(path);
        self.save_prefs();
    }

    /// Leaves Home with no page of a module on it, for the next one to take its place.
    pub(super) fn clear_pages(&mut self) {
        self.structures = None;
        self.heat = None;
        self.stress = None;
        self.solids = None;
        self.tools = None;
        self.new_case = None;
        self.stl = None;
        self.notice = None;
        self.home = true;
    }

    /// Shows a study on the page of its module, with the file it is kept in when it has one.
    pub(super) fn show_study(&mut self, study: Study, file: Option<PathBuf>) {
        self.clear_pages();
        match study {
            Study::Heat(setup) => {
                let mut page = crate::heat::Heat::new("");
                page.draft = setup.drawn.as_ref().map(crate::drawn_plate::Draft::of);
                page.setup = setup;
                page.example = None;
                page.file = file;
                self.heat = Some(page);
            }
            Study::Stress(setup) => {
                let mut page = crate::stress::Stress::new("");
                page.draft = setup.drawn.as_ref().map(crate::drawn_plate::Draft::of);
                page.setup = setup;
                page.example = None;
                page.file = file;
                self.stress = Some(page);
            }
            Study::Solids(setup) => {
                let mut page = crate::solids::Solids::new("");
                page.draft = setup
                    .piece
                    .as_ref()
                    .map(|p| crate::drawn_plate::Draft::of(&p.sketch));
                page.setup = setup;
                page.example = None;
                page.file = file;
                self.solids = Some(page);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_opens_on_its_list_and_new_starts_a_drawing() {
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(crate::prefs::Prefs::default(), None);
        app.show_heat("");
        assert!(app.heat.as_ref().is_some_and(|p| p.start));
        app.module_pick(&ctx, ("heat", Pick::New(0)));
        let page = app.heat.as_ref().unwrap();
        assert!(!page.start && page.setup.drawn.is_some() && page.file.is_none());
        app.show_solids("");
        app.module_pick(&ctx, ("solids", Pick::New(1)));
        let page = app.solids.as_ref().unwrap();
        assert!(!page.start && page.setup.piece.is_some());
    }

    #[test]
    fn a_saved_study_opens_on_the_page_of_its_module() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plate.vstress");
        let mut setup = crate::stress::Stress::new("").setup;
        setup.width = 0.7;
        Study::Stress(setup).save(&file).unwrap();
        let mut app = VortiaApp::with_prefs(crate::prefs::Prefs::default(), None);
        app.open_path(&ctx, &file);
        let page = app.stress.as_ref().unwrap();
        assert!(!page.start);
        assert_eq!(page.file.as_deref(), Some(file.as_path()));
        assert!((page.setup.width - 0.7).abs() < 1e-12);
        assert_eq!(app.prefs.recent.first(), Some(&file));
    }

    #[test]
    fn one_drawing_goes_from_heat_to_stress_solids_and_fluids() {
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(crate::prefs::Prefs::default(), None);
        app.show_heat("");
        app.module_pick(&ctx, ("heat", Pick::New(2)));
        let sketch = app.heat.as_ref().unwrap().setup.drawn.clone().unwrap();
        app.heat.as_mut().unwrap().send = Some("stress");
        app.send_sketches();
        assert!(app.heat.is_none());
        let stress = app.stress.as_ref().unwrap();
        assert_eq!(stress.setup.drawn.as_ref(), Some(&sketch));
        app.stress.as_mut().unwrap().send = Some("solids");
        app.send_sketches();
        let piece = app.solids.as_ref().unwrap().setup.piece.as_ref().unwrap();
        assert_eq!(piece.sketch, sketch);
        app.solids.as_mut().unwrap().send = Some("fluids");
        app.send_sketches();
        assert!(app.solids.is_none());
        assert!(app.new_case.is_some());
    }

    #[test]
    fn a_blank_drawing_of_a_study_opens_the_cad_editor() {
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(crate::prefs::Prefs::default(), None);
        app.show_heat("");
        app.module_pick(&ctx, ("heat", Pick::New(3)));
        app.open_cad();
        assert!(app.new_case.as_ref().is_some_and(|f| f.in_studio()));
        app.open_cad();
        assert!(app.new_case.is_some() && app.heat.is_some());
    }

    #[test]
    fn leaving_the_editor_keeps_or_discards_the_drawing_of_a_study() {
        let ctx = Context::default();
        let open = |new: usize| {
            let mut app = VortiaApp::with_prefs(crate::prefs::Prefs::default(), None);
            app.show_heat("");
            app.module_pick(&ctx, ("heat", Pick::New(new)));
            if let Some(draft) = app.heat.as_mut().and_then(|p| p.draft.as_mut()) {
                draft.editing = true;
            }
            app.open_cad();
            app
        };
        let edges = |app: &VortiaApp| {
            app.heat
                .as_ref()
                .and_then(|p| p.draft.as_ref())
                .map(|d| d.editor.sketch().entities.len())
        };
        let leave = |app: &mut VortiaApp, keep: bool| {
            if let Some(form) = &mut app.new_case {
                form.leave_cad(keep);
            }
            app.open_cad();
        };
        // Done takes the closed outline back; Discard keeps the one there was.
        for (keep, more) in [(true, 1), (false, 0)] {
            let mut app = open(0);
            let before = edges(&app);
            if let Some(form) = &mut app.new_case {
                form.break_first_edge();
            }
            leave(&mut app, keep);
            assert_eq!(edges(&app), before.map(|n| n + more));
            assert!(app.new_case.is_none() && app.heat.as_ref().is_some_and(|p| !p.start));
        }
        // A blank drawing leaves nothing to study, whichever way it is left.
        for keep in [true, false] {
            let mut app = open(3);
            leave(&mut app, keep);
            assert!(
                app.heat
                    .as_ref()
                    .is_some_and(|p| p.start && p.draft.is_none())
            );
        }
    }
}
