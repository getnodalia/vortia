//! Home's "New > Mixing elbow" and "New > Inside a CAD file": the flow inside a part whose
//! surface is made of pieces, each an inlet, an outlet, a symmetry plane or a wall
//! (`vortia_cases::Inside`).
//!
//! The elbow is made from its sizes; any other part is read from a file, away from the window.
//! The part is shown with its pieces in the colours of what they are, and a click picks one.

use std::path::Path;
use std::sync::Arc;

use eframe::egui::{self, Color32, Context, DragValue, PointerButton, RichText, Sense, Ui};
use nodalia_theme::{Palette, for_egui};
use vortia_cases::{EddyModel, Geometry, Inside, Opening, PIECE_EDGE, Passages, Piece, Stream};
use vortia_mesh::elbow::MixingElbow;
use vortia_mesh::repair::Report;
use vortia_mesh::stl::{Stl, Summary};

use super::imported::{Recipe, repair_lines, repair_ui};
use super::newcase::{grid, rounded, row, value};
use super::results::{Slot, spawn};
use crate::engine_es::message;
use crate::i18n::tr;
use crate::surface::{Camera, Surface};
use crate::viewer;

/// The room the pieces take before their list scrolls.
const LIST: f32 = 380.0;
const PICTURE: f32 = 300.0;
/// The room of a piece's mark and of its name.
const DOT: f32 = 14.0;
const NAME: f32 = 110.0;

/// How a file becomes a part.
#[derive(Clone, Copy, PartialEq)]
struct Making {
    /// What every length of the file is multiplied by.
    scale: f64,
    /// The angle the surface is cut into faces at, or `None` to keep the parts of the file.
    edge: Option<f64>,
    /// When the file is the solid part, the number of the passage in it to take: 1 is the most
    /// voluminous.
    passage: Option<usize>,
}

/// The surface read from a file.
struct Read {
    surface: Arc<Stl>,
    summary: Summary,
    repaired: Vec<String>,
}

/// A part read from a file.
#[derive(Default)]
struct FromFile {
    file: String,
    read: Option<Read>,
    reading: Slot<(Stl, Vec<String>)>,
    repairing: Slot<(Stl, Report)>,
    making: Slot<(Made, Option<Passages>)>,
    /// What was found inside a solid part.
    passages: Option<Passages>,
    /// What the part is asked to be made with, and what the last one was.
    wanted: Option<Making>,
    made: Option<Making>,
    problem: Option<String>,
    notes: Vec<String>,
}

/// A part with the surface that shows it.
type Made = (Box<Inside>, Surface);

enum Source {
    Elbow(MixingElbow),
    File(Box<FromFile>),
}

/// The openings, or why there are none, and what they were worked out for.
struct Found {
    pieces: Vec<Piece>,
    viscosity: f64,
    openings: Result<Vec<Opening>, String>,
}

/// The form of a case inside a part.
pub(super) struct InsideForm {
    source: Source,
    part: Option<Box<Inside>>,
    picture: Option<(Surface, Camera)>,
    /// The piece picked in the picture or in the list.
    picked: Option<usize>,
    openings: Option<Found>,
    /// Why the elbow cannot be made with its sizes.
    problem: Option<String>,
}

/// A length in metres to four figures, with no exponent for what a part measures.
fn length(value: f64) -> String {
    if (1.0e-5..1.0e6).contains(&value) {
        let decimals = (3.0 - value.log10().floor()).clamp(0.0, 9.0) as usize;
        let text = format!("{value:.decimals$}");
        if text.contains('.') {
            return text.trim_end_matches('0').trim_end_matches('.').to_owned();
        }
        return text;
    }
    rounded(value)
}

fn has_parts(surface: &Stl) -> bool {
    surface.parts.len() > 1 && surface.part_of_each().is_some()
}

fn make(surface: &Stl, making: Making) -> Result<(Made, Option<Passages>), String> {
    let mut surface = surface.clone();
    if making.scale != 1.0 {
        surface.scale(making.scale).map_err(|e| e.to_string())?;
    }
    let (part, passages) = if let Some(passage) = making.passage {
        let (part, passages) =
            Inside::of_solid(&surface, passage, making.edge.unwrap_or(PIECE_EDGE))
                .map_err(|e| e.to_string())?;
        (part, Some(passages))
    } else {
        if let Some(edge) = making.edge {
            surface = surface.split_at_edges(edge);
        }
        (Inside::new(surface), None)
    };
    let picture = Surface::from_parts(&part.surface);
    Ok(((Box::new(part), picture), passages))
}

impl FromFile {
    /// Starts reading the file named, and lets go of what was read before.
    fn load(&mut self, ctx: &Context) {
        let file = self.file.trim().to_owned();
        *self = Self {
            file: file.clone(),
            ..Self::default()
        };
        if file.is_empty() {
            self.problem = Some(tr("Say which file to read.").into());
            return;
        }
        self.reading = spawn(ctx, move || {
            vortia_cad::load_with_notes(Path::new(&file)).map_err(|e| e.to_string())
        });
    }

    fn is_busy(&self) -> bool {
        self.reading.is_working() || self.repairing.is_working() || self.making.is_working()
    }

    /// Takes in what was read, repaired and made since the last frame, and starts making the part
    /// again when it is asked for in another way.
    fn poll(&mut self, ctx: &Context) -> Option<Made> {
        match self.reading.take() {
            Some(Ok((surface, notes))) => {
                self.wanted = Some(Making {
                    scale: 1.0,
                    edge: (!has_parts(&surface)).then_some(PIECE_EDGE),
                    passage: None,
                });
                self.read = Some(Read {
                    summary: surface.summary(),
                    surface: Arc::new(surface),
                    repaired: Vec::new(),
                });
                self.notes = notes;
            }
            Some(Err(e)) => self.problem = Some(e),
            None => {}
        }
        if let (Some(result), Some(read)) = (self.repairing.take(), &mut self.read) {
            match result {
                Ok((surface, report)) => {
                    read.surface = Arc::new(surface);
                    read.repaired = repair_lines(&report);
                    read.summary = report.after;
                    self.made = None;
                }
                Err(e) => read.repaired = vec![e],
            }
        }
        let made = match self.making.take() {
            Some(Ok((made, passages))) => {
                self.passages = passages;
                self.problem = None;
                Some(made)
            }
            Some(Err(e)) => {
                self.problem = Some(e);
                None
            }
            None => None,
        };
        if let (Some(read), Some(wanted)) = (&self.read, self.wanted)
            && self.made != Some(wanted)
            && !self.is_busy()
        {
            let surface = Arc::clone(&read.surface);
            self.made = Some(wanted);
            self.making = spawn(ctx, move || make(&surface, wanted));
        }
        made
    }

    fn ui(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.file)
                    .frame(crate::app::field(ui))
                    .hint_text(tr("A .stl, .obj, .ply, .gltf, .glb or .step file"))
                    .desired_width(320.0),
            );
            if ui
                .add_enabled(!self.is_busy(), egui::Button::new(tr("Read file")))
                .clicked()
            {
                self.load(ui.ctx());
            }
            if self.reading.is_working() {
                ui.spinner();
                ui.label(tr("Reading the geometry…"));
            }
        });
        if let Some(problem) = &self.problem {
            ui.colored_label(ui.visuals().error_fg_color, message(problem));
        }
        for note in &self.notes {
            ui.colored_label(ui.visuals().warn_fg_color, note);
        }
        let (Some(read), Some(wanted)) = (&self.read, &mut self.wanted) else {
            return;
        };
        ui.add_space(8.0);
        grid(ui, "new_inside_file", |ui| {
            row(ui, tr("Scale of the file"), |ui| {
                ui.add(
                    DragValue::new(&mut wanted.scale)
                        .speed(0.0001)
                        .range(1.0e-9..=1.0e9)
                        .max_decimals(9),
                )
                .on_hover_text(tr("Multiplies every length of the file: 0.001 turns the millimetres of an STL, OBJ, PLY or glTF into metres. A STEP file carries its own unit."));
            });
            let of = |axis: usize| {
                let at = |v: [f64; 3]| v.get(axis).copied().unwrap_or(0.0);
                (at(read.summary.high) - at(read.summary.low)) * wanted.scale
            };
            let size = format!(
                "{} × {} × {} m",
                length(of(0)),
                length(of(1)),
                length(of(2))
            );
            row(ui, tr("Size of the part"), |ui| {
                ui.label(size);
            });
            row(ui, tr("The file is"), |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(wanted.passage.is_none(), tr("The space the fluid fills"))
                        .clicked()
                    {
                        wanted.passage = None;
                    }
                    if ui
                        .selectable_label(wanted.passage.is_some(), tr("The solid part"))
                        .on_hover_text(tr("Vortia finds the space inside the part and closes its openings, which have to be in flat faces."))
                        .clicked()
                    {
                        wanted.passage.get_or_insert(1);
                    }
                });
            });
            let several = self.passages.as_ref().map_or(0, |p| p.found.len());
            if let Some(passage) = &mut wanted.passage
                && several > 1
            {
                row(ui, tr("Passage inside it"), |ui| {
                    ui.add(
                        DragValue::new(passage)
                            .speed(0.05)
                            .range(1..=several)
                            .suffix(format!(" / {several}")),
                    )
                    .on_hover_text(tr(
                        "1 is the one with the most volume. Bolt holes count as passages too.",
                    ));
                });
            }
            if wanted.passage.is_none() && has_parts(&read.surface) {
                row(ui, tr("Pieces"), |ui| {
                    if ui
                        .selectable_label(wanted.edge.is_none(), tr("Those of the file"))
                        .clicked()
                    {
                        wanted.edge = None;
                    }
                    if ui
                        .selectable_label(wanted.edge.is_some(), tr("One for each face"))
                        .clicked()
                    {
                        wanted.edge.get_or_insert(PIECE_EDGE);
                    }
                });
            }
            if let Some(edge) = &mut wanted.edge {
                row(ui, tr("A new face begins at an angle of"), |ui| {
                    ui.add(
                        DragValue::new(edge)
                            .speed(0.5)
                            .range(1.0..=90.0)
                            .suffix("°"),
                    );
                });
            }
        });
        if wanted.passage.is_some() && self.passages.as_ref().is_some_and(|p| p.not_flat > 0) {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr("Some holes come out through a face that is not flat, and their passages are left out: end them on a flat face in the CAD program."),
            );
        }
        repair_ui(
            ui,
            &read.surface,
            &read.summary,
            &read.repaired,
            &mut self.repairing,
        );
    }
}

impl InsideForm {
    /// Fluent's mixing elbow.
    pub(super) fn elbow() -> Self {
        let mut form = Self {
            source: Source::Elbow(MixingElbow::default()),
            part: None,
            picture: None,
            picked: None,
            openings: None,
            problem: None,
        };
        form.make_elbow();
        // From where both the main inlet and the outlet are seen.
        if let Some((_, camera)) = &mut form.picture {
            camera.yaw = -0.6;
            camera.zoom_by(1.25);
        }
        form
    }

    /// A part still to be read from a file.
    pub(super) fn file() -> Self {
        Self {
            source: Source::File(Box::default()),
            part: None,
            picture: None,
            picked: None,
            openings: None,
            problem: None,
        }
    }

    pub(super) fn is_busy(&self) -> bool {
        matches!(&self.source, Source::File(f) if f.is_busy())
    }

    fn make_elbow(&mut self) {
        let Source::Elbow(sizes) = &self.source else {
            return;
        };
        match Inside::elbow(sizes) {
            Ok(part) => {
                let picture = Surface::from_parts(&part.surface);
                self.accept((Box::new(part), picture));
                self.problem = None;
            }
            Err(e) => self.problem = Some(e.to_string()),
        }
    }

    /// Takes a part made anew. What was said of the one before stays: its fluid and mesh, and its
    /// pieces when they are the same.
    fn accept(&mut self, (mut part, picture): Made) {
        if let Some(old) = self.part.take() {
            let names = |p: &Inside| -> Vec<String> {
                p.surface.parts.iter().map(|p| p.name.clone()).collect()
            };
            if names(&old) == names(&part) {
                part.pieces = old.pieces;
                part.levels = old.levels;
            } else {
                self.picked = None;
            }
            part.viscosity = old.viscosity;
            part.prandtl = old.prandtl;
            part.rho_cp = old.rho_cp;
            part.cell = old.cell;
            part.y_plus = old.y_plus;
            part.model = old.model;
            part.layers = old.layers;
        }
        let camera = match self.picture.take() {
            Some((_, camera)) => camera,
            None => viewer::fitted_camera(&picture),
        };
        self.picture = Some((picture, camera));
        self.part = Some(part);
        self.openings = None;
    }

    /// Reads the file named, and makes its part, before going on.
    #[cfg(test)]
    pub(super) fn load_now(&mut self, file: &str) {
        let ctx = Context::default();
        if let Source::File(f) = &mut self.source {
            f.file = file.to_owned();
            f.load(&ctx);
        }
        self.settle(&ctx);
    }

    /// A square pipe read from a file in `dir`, from one of its small ends to the other.
    #[cfg(test)]
    pub(super) fn prepare_for_test(&mut self, dir: &std::path::Path) {
        self.load_now(&pipe(dir));
        if let Some(part) = &mut self.part {
            part.set_piece("face-5", "inlet").unwrap();
            part.set_piece("face-6", "outlet").unwrap();
        }
    }

    #[cfg(test)]
    fn settle(&mut self, ctx: &Context) {
        self.poll(ctx);
        while self.is_busy() {
            std::thread::yield_now();
            self.poll(ctx);
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if let Source::File(f) = &mut self.source
            && let Some(made) = f.poll(ctx)
        {
            self.accept(made);
        }
    }

    /// How to work out the case the form describes, away from the window, or why it cannot be
    /// made yet.
    pub(super) fn recipe(&self) -> Result<Recipe, String> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        if let Source::File(f) = &self.source
            && let Some(problem) = &f.problem
        {
            // What is shown is not what was asked for.
            return Err(problem.clone());
        }
        let Some(part) = &self.part else {
            return Err(tr("Read a file first.").into());
        };
        let part = part.as_ref().clone();
        Ok(Box::new(move || {
            // Refuse here, with the mesher's own words, rather than after a folder is made.
            part.spec().map_err(|e| e.to_string())?;
            Ok(Geometry::Inside(part))
        }))
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, p: &Palette) {
        self.poll(ui.ctx());
        match &mut self.source {
            Source::File(f) => f.ui(ui),
            Source::Elbow(sizes) => {
                let before = *sizes;
                elbow_sizes(ui, sizes);
                if *sizes != before {
                    self.make_elbow();
                }
                if let Some(problem) = &self.problem {
                    ui.colored_label(ui.visuals().error_fg_color, message(problem));
                }
            }
        }
        let (Some(part), Some((surface, camera))) = (&mut self.part, &mut self.picture) else {
            return;
        };
        ui.add_space(8.0);
        picture(ui, p, surface, camera, part, &mut self.picked);
        ui.add_space(8.0);
        let openings = match &mut self.openings {
            Some(f) if f.pieces == part.pieces && f.viscosity == part.viscosity => &f.openings,
            stale => {
                &stale
                    .insert(Found {
                        pieces: part.pieces.clone(),
                        viscosity: part.viscosity,
                        openings: part.openings().map_err(|e| e.to_string()),
                    })
                    .openings
            }
        };
        let known: &[Opening] = openings.as_deref().unwrap_or(&[]);
        egui::ScrollArea::vertical()
            .id_salt("new_inside_pieces")
            .max_height(LIST)
            .min_scrolled_height(LIST)
            .auto_shrink([false, true])
            .show(ui, |ui| pieces(ui, p, part, known, &mut self.picked));
        if let Err(problem) = openings {
            ui.colored_label(for_egui::color(p.status_warning_fg), message(problem));
        }
        ui.add_space(8.0);
        fluid_and_mesh(ui, part, known);
    }
}

fn elbow_sizes(ui: &mut Ui, e: &mut MixingElbow) {
    grid(ui, "new_elbow", |ui| {
        for (label, v) in [
            (tr("Diameter of the main pipe"), &mut e.diameter),
            (tr("Diameter of the side pipe"), &mut e.side_diameter),
            (tr("Radius of the bend"), &mut e.bend),
            (tr("Straight run before the bend"), &mut e.inlet),
            (tr("Straight run after the bend"), &mut e.outlet),
            (
                tr("Side pipe, from the centre of the bend"),
                &mut e.side_offset,
            ),
            (
                tr("Start of the side pipe, below the centre"),
                &mut e.side_start,
            ),
        ] {
            row(ui, label, |ui| value(ui, v, "m"));
        }
    });
}

/// The colour of a piece: what comes in blue, what goes out red, the symmetry planes green and
/// the walls grey, warmer when they are heated.
fn color(piece: Option<&Piece>) -> Color32 {
    match piece {
        Some(Piece::Inlet(_)) => Color32::from_rgb(0x4c, 0x8b, 0xf5),
        Some(Piece::Outlet) => Color32::from_rgb(0xe0, 0x5b, 0x5b),
        Some(Piece::Symmetry) => Color32::from_rgb(0x2f, 0xb3, 0x8c),
        Some(Piece::WarmWall(_) | Piece::HeatedWall(_)) => Color32::from_rgb(0xf0, 0x8c, 0x3a),
        Some(Piece::Wall) | None => Color32::from_rgb(0xa9, 0xb1, 0xbd),
    }
}

/// The part, which a drag turns and a click picks a piece of.
fn picture(
    ui: &mut Ui,
    p: &Palette,
    surface: &Surface,
    camera: &mut Camera,
    part: &Inside,
    picked: &mut Option<usize>,
) {
    let size = egui::vec2(ui.available_width(), PICTURE);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 10.0, for_egui::color(p.surface_sunken));
    let drag = response.drag_delta();
    let per_radius = (rect.width().min(rect.height()) / 2.0 * camera.zoom * 0.9).max(1.0);
    if response.dragged_by(PointerButton::Primary) {
        let turn = 0.01 * crate::gestures::orbit_speed();
        camera.orbit(drag.x * turn, drag.y * turn);
    } else if response.dragged() {
        camera.pan[0] += drag.x / per_radius;
        camera.pan[1] -= drag.y / per_radius;
    }
    if response.hovered() {
        let gesture = crate::gestures::read(ui, 0.002);
        camera.pan[0] += gesture.pan.x / per_radius;
        camera.pan[1] -= gesture.pan.y / per_radius;
        if gesture.zoom != 1.0 {
            camera.zoom_by(gesture.zoom);
        }
    }
    if response.double_clicked() {
        *camera = viewer::fitted_camera(surface);
    }
    let colors: Vec<Color32> = (0..part.pieces.len())
        .map(|i| color(part.pieces.get(i)))
        .collect();
    let accent = for_egui::color(p.accent_default);
    let edge = for_egui::color(p.text_tertiary);
    let clicked = response.clicked();
    let pointer = response.interact_pointer_pos().filter(|_| clicked);
    let under = viewer::pieces(
        &painter,
        rect,
        surface,
        camera,
        &colors,
        (*picked, accent, edge),
        pointer,
    );
    if clicked {
        *picked = under;
        ui.ctx().request_repaint();
    }
}

/// A piece can be any of these; the numbers are what it starts with.
fn choices() -> [(&'static str, Piece); 6] {
    [
        (tr("Wall"), Piece::Wall),
        (tr("Wall at a temperature"), Piece::WarmWall(313.15)),
        (tr("Heated wall"), Piece::HeatedWall(10_000.0)),
        (tr("Inlet"), Piece::Inlet(Stream::default())),
        (tr("Outlet"), Piece::Outlet),
        (tr("Symmetry plane"), Piece::Symmetry),
    ]
}

/// A line for each piece: what it is, its numbers and, at an opening, its Reynolds number.
fn pieces(
    ui: &mut Ui,
    p: &Palette,
    part: &mut Inside,
    openings: &[Opening],
    picked: &mut Option<usize>,
) {
    let secondary = for_egui::color(p.text_secondary);
    let choices = choices();
    let shown = picked.to_owned();
    let last = ui.scope_id().with("inside_last_picked");
    let news = ui.data(|d| d.get_temp::<Option<usize>>(last)) != Some(shown);
    ui.data_mut(|d| d.insert_temp(last, shown));
    for (i, (piece, side)) in part.pieces.iter_mut().zip(&part.surface.parts).enumerate() {
        let line = ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(DOT, 18.0), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 5.0, color(Some(piece)));
            let left = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(egui::vec2(NAME, 28.0), left, |ui| {
                ui.set_min_width(NAME);
                let name = egui::Button::selectable(shown == Some(i), side.name.as_str());
                if ui.add(name.truncate()).clicked() {
                    *picked = if shown == Some(i) { None } else { Some(i) };
                }
            });
            let same =
                |other: &Piece| std::mem::discriminant(other) == std::mem::discriminant(piece);
            let now = choices.iter().find(|(_, c)| same(c)).map_or("", |c| c.0);
            let mut turned = None;
            egui::ComboBox::from_id_salt(("inside_piece", i))
                .selected_text(now)
                .width(150.0)
                .height(300.0)
                .show_ui(ui, |ui| {
                    for (title, choice) in choices {
                        if ui.selectable_label(same(&choice), title).clicked() && !same(&choice) {
                            turned = Some(choice);
                        }
                    }
                });
            if let Some(turned) = turned {
                *piece = turned;
                *picked = Some(i);
            }
            match piece {
                Piece::WarmWall(t) => value(ui, t, "K"),
                Piece::HeatedWall(q) => value(ui, q, "W/m²"),
                _ => {}
            }
            if let Some(o) = openings.iter().find(|o| o.name == side.name) {
                ui.label(RichText::new(format!("Re {}", rounded(o.reynolds))).color(secondary));
            }
        });
        // The stream that comes in, under the name of its inlet.
        if let Piece::Inlet(stream) = piece {
            ui.horizontal(|ui| {
                ui.add_space(DOT + ui.spacing().item_spacing.x);
                value(ui, &mut stream.speed, "m/s");
                value(ui, &mut stream.temperature, "K");
                let mut percent = 100.0 * stream.intensity;
                let field = DragValue::new(&mut percent)
                    .speed(0.05)
                    .range(0.01..=100.0)
                    .max_decimals(3)
                    .suffix(format!(" % {}", tr("turbulence")));
                if ui.add(field).changed() {
                    stream.intensity = percent / 100.0;
                }
            });
        }
        // The one picked in the picture comes into the list's room.
        if news && shown == Some(i) {
            line.response.scroll_to_me(None);
        }
    }
}

fn fluid_and_mesh(ui: &mut Ui, part: &mut Inside, openings: &[Opening]) {
    grid(ui, "new_inside_fluid", |ui| {
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut part.viscosity, "m²/s")
        });
        if part.has_heat() {
            row(ui, tr("Prandtl number"), |ui| {
                value(ui, &mut part.prandtl, "")
            });
            row(ui, tr("Heat capacity per volume"), |ui| {
                value(ui, &mut part.rho_cp, "J/(m³·K)")
            });
        }
        row(
            ui,
            tr("Cell size away from the walls (0: automatic)"),
            |ui| value(ui, &mut part.cell, "m"),
        );
        row(ui, tr("Most layers on the walls"), |ui| {
            ui.add(DragValue::new(&mut part.layers).range(0..=vortia_mesh::bodymesh::MAX_LAYERS));
        });
        if part.layers > 0 && !openings.is_empty() && !part.is_laminar().unwrap_or(true) {
            row(ui, tr("First cell y+"), |ui| {
                value(ui, &mut part.y_plus, "")
            });
        }
        if !openings.is_empty() && !part.is_laminar().unwrap_or(true) {
            row(ui, tr("Turbulence model"), |ui| {
                ui.horizontal(|ui| {
                    for (model, title) in [
                        (EddyModel::KOmegaSst, "k-ω SST"),
                        (EddyModel::RealizableKEpsilon, tr("Realizable k-ε")),
                    ] {
                        if ui.selectable_label(part.model == model, title).clicked()
                            && part.model != model
                        {
                            part.choose_model(model);
                        }
                    }
                });
            });
        }
        if part.has_heat()
            && let Ok(Some(mixed)) = part.mixed_temperature()
        {
            row(ui, tr("Temperature once mixed"), |ui| {
                ui.label(format!("{mixed:.2} K"));
            });
        }
    });
}

/// The file of a square pipe along x, 4 long and 1 wide, in one solid.
#[cfg(test)]
fn pipe(dir: &std::path::Path) -> String {
    let v = |i: usize| {
        let on = |bit: usize| u8::from(i & bit != 0);
        format!("vertex {} {} {}\n", 4 * on(1), on(2), on(4))
    };
    let mut s = String::from("solid pipe\n");
    for [a, b, c, d] in [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ] {
        for t in [[a, b, c], [a, c, d]] {
            s += "facet normal 0 0 0\nouter loop\n";
            s.extend(t.map(v));
            s += "endloop\nendfacet\n";
        }
    }
    let path = dir.join("pipe.stl");
    std::fs::write(&path, s + "endsolid pipe\n").unwrap();
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_elbow_keeps_its_streams_when_a_size_changes() {
        let mut form = InsideForm::elbow();
        assert!(matches!(form.recipe().unwrap()(), Ok(Geometry::Inside(_))));
        let part = form.part.as_mut().unwrap();
        part.set("hot-inlet.speed", 2.0).unwrap();
        part.cell = 0.01;
        part.choose_model(EddyModel::RealizableKEpsilon);
        if let Source::Elbow(sizes) = &mut form.source {
            sizes.outlet = 0.3;
        }
        form.make_elbow();
        let part = form.part.as_ref().unwrap();
        assert_eq!(part.cell, 0.01);
        assert_eq!(part.model, EddyModel::RealizableKEpsilon);
        assert!(
            part.pieces
                .iter()
                .any(|p| matches!(p, Piece::Inlet(s) if s.speed == 2.0))
        );
        // Sizes that cannot be are said, and no case is made of the elbow before.
        if let Source::Elbow(sizes) = &mut form.source {
            sizes.bend = 0.01;
        }
        form.make_elbow();
        assert!(form.problem.is_some() && form.recipe().is_err());
    }

    #[test]
    fn a_part_with_no_names_is_cut_into_its_faces() {
        let dir = tempfile::tempdir().unwrap();
        let mut form = InsideForm::file();
        assert!(form.recipe().is_err());
        form.load_now("/no/such/file.stl");
        assert!(form.part.is_none());
        assert!(matches!(&form.source, Source::File(f) if f.problem.is_some()));
        form.load_now(&pipe(dir.path()));
        let part = form.part.as_mut().unwrap();
        assert_eq!(part.surface.parts.len(), 6);
        // The openings are the two small ends.
        assert!(part.openings().is_err());
        part.set_piece("face-5", "inlet").unwrap();
        part.set_piece("face-6", "outlet").unwrap();
        assert_eq!(part.openings().unwrap().len(), 2);
        // The scale reaches the part, which keeps what its pieces are.
        if let Source::File(f) = &mut form.source {
            f.wanted.as_mut().unwrap().scale = 0.01;
        }
        form.settle(&Context::default());
        let Geometry::Inside(part) = form.recipe().unwrap()().unwrap() else {
            panic!("a part is a flow inside it");
        };
        let openings = part.openings().unwrap();
        assert!((openings[0].area - 1.0e-4).abs() < 1.0e-12);
        // Taken for a solid part it has no passage, and no case is made of the part before.
        if let Source::File(f) = &mut form.source {
            f.wanted.as_mut().unwrap().passage = Some(1);
        }
        form.settle(&Context::default());
        assert!(form.recipe().is_err());
    }

    #[test]
    fn a_solid_part_is_a_flow_in_one_of_its_passages() {
        let mut form = InsideForm::file();
        form.load_now(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../vortia-cases/tests/data/block.stl"
        ));
        for (passage, volume) in [(1, 5.0e5), (2, 1.0e5)] {
            if let Source::File(f) = &mut form.source {
                f.wanted.as_mut().unwrap().passage = Some(passage);
            }
            form.settle(&Context::default());
            let part = form.part.as_mut().unwrap();
            assert!((part.surface.summary().volume.unwrap() / volume - 1.0).abs() < 1.0e-9);
            part.set_piece("opening-1", "inlet").unwrap();
            assert!(form.recipe().is_ok());
            assert!(matches!(&form.source, Source::File(f)
                if f.passages.as_ref().is_some_and(|p| p.found.len() == 2)));
        }
    }
}
