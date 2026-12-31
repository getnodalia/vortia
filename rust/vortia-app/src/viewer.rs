//! The mesh viewer: the surface of a case drawn by egui, turned with the mouse. The geometry is
//! in [`crate::surface`]; this draws it, on the CPU, so it runs wherever egui does.

use crate::i18n::{tr, trf};
use eframe::egui::{
    self, Color32, CornerRadius, Mesh, PointerButton, Pos2, Sense, Stroke, Vec2, vec2,
};

use nodalia_theme::{Palette, for_egui, icons, slider::Capsule};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use crate::edgepick::{self, FeatureEdge};
use crate::facepaint::FacePaint;
use crate::fieldview::{self, CellValues};
use crate::flowlines::{self, FlowLines};
use crate::player::{self, Player};
use crate::section::{self, Loaded, Section};
use crate::surface::{Camera, Cut, Surface};

/// Outlines are drawn for surfaces up to this many faces; beyond it they would cost more than
/// they show.
const MAX_OUTLINED_FACES: usize = 8_000;
/// Whether a viewer starts with the cell edges drawn, set from the Preferences.
static DEFAULT_CELL_EDGES: AtomicBool = AtomicBool::new(true);

/// Makes the viewers opened from now on start with the cell edges drawn, or not.
pub fn set_default_cell_edges(on: bool) {
    DEFAULT_CELL_EDGES.store(on, Ordering::Relaxed);
}

/// The width of the display panel's controls.
const PANEL: f32 = 248.0;
/// The width of the colour scale shown while the panel is shut.
const SCALE: f32 = 200.0;
/// The room between what floats and the picture's edge.
const GAP: f32 = 12.0;
/// The height of the pill that opens the panel, frame included.
const PILL: f32 = 40.0;

/// The colours of the patches, in turn; the ones that close the domain in 2-D are grey.
const PALETTE: [Color32; 7] = [
    Color32::from_rgb(0x4c, 0x8b, 0xf5),
    Color32::from_rgb(0xf0, 0x8c, 0x3a),
    Color32::from_rgb(0x2f, 0xb3, 0x8c),
    Color32::from_rgb(0x9b, 0x6b, 0xe0),
    Color32::from_rgb(0xe0, 0x5b, 0x8a),
    Color32::from_rgb(0xd0, 0xb0, 0x2c),
    Color32::from_rgb(0x4f, 0xb8, 0xd8),
];

/// The colour of a patch of `kind`, the `index`-th of its mesh.
pub fn patch_color(kind: &str, index: usize) -> Color32 {
    if is_closing(kind) {
        Color32::from_rgb(0x8a, 0x92, 0x9c)
    } else {
        PALETTE
            .get(index % PALETTE.len())
            .copied()
            .unwrap_or(Color32::GRAY)
    }
}

/// Whether patches of this kind close the domain (the sides of a 2-D or wedge case) rather
/// than bound the flow.
fn is_closing(kind: &str) -> bool {
    matches!(
        kind,
        "empty" | "wedge" | "symmetry" | "symmetryPlane" | "cyclic"
    )
}

/// Where the viewer finds the fields of the case: its folder, the times written and the field
/// files of the latest of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub dir: PathBuf,
    pub times: Vec<String>,
    pub fields: Vec<String>,
}

pub struct Viewer {
    surface: Surface,
    camera: Camera,
    visible: Vec<bool>,
    outlines: bool,
    /// The field the surface is coloured with, or none for the colours of the patches.
    field: Option<String>,
    /// The time it is read at; the latest written when none is chosen.
    time: Option<String>,
    values: Option<Result<CellValues, String>>,
    archived: bool,
    values_rx: Option<Receiver<Result<CellValues, String>>>,
    /// What `values` (or the read in flight) is of.
    requested: Option<(String, String)>,
    /// Whether streamlines and arrows are drawn over a vector field.
    lines: bool,
    arrows: bool,
    flow: Option<Result<FlowLines, String>>,
    flow_rx: Option<Receiver<Result<FlowLines, String>>>,
    flow_requested: Option<(String, String)>,
    /// A plane through the volume: the half in front of it is cut away and the cells it crosses
    /// are coloured with the field.
    slice: bool,
    slice_axis: usize,
    /// Where the plane is, 0 to 1 of the way through the mesh.
    slice_pos: f32,
    /// The case, read once for the sections.
    case: Option<Loaded>,
    case_rx: Option<Receiver<Result<Loaded, String>>>,
    /// The field in the solid region of a conjugate heat transfer case, for its cut.
    solid_values: Option<Result<CellValues, String>>,
    solid_rx: Option<Receiver<Result<CellValues, String>>>,
    solid_requested: Option<(String, String)>,
    section: Option<Result<Section, String>>,
    section_rx: Option<Receiver<Result<Section, String>>>,
    /// The axis and position (in thousandths) the section shown, or the one in flight, is of.
    section_asked: Option<(usize, i32)>,
    /// Where the picture was drawn on the last frame, in points.
    picture_rect: egui::Rect,
    /// A saved picture in flight, and what came of the last one.
    picture_rx: Option<Receiver<(bool, String)>>,
    picture_note: Option<(bool, String)>,
    /// The edges of a modelled part that can be picked with the mouse, when it is being done.
    picking: Option<Picking>,
    /// A number for each face of some walls, painted in place of the field.
    paint: Option<FacePaint>,
    /// Whether the choices over the picture are open.
    legend_open: bool,
    /// The playback of the times the solver wrote.
    player: Player,
}

/// The edges a person is choosing among, and what they did with them.
struct Picking {
    edges: Vec<FeatureEdge>,
    /// The points already chosen, drawn as chosen.
    chosen: Vec<[f64; 3]>,
    /// The edge under the pointer.
    hover: Option<usize>,
    /// The edge clicked on the last frame, for whoever asked to pick.
    clicked: Option<FeatureEdge>,
}

/// How near the pointer must be to an edge, in points, to mean it.
const PICK_REACH: f32 = 8.0;

/// The camera radius is half the longest side. Fit the full diagonal for
/// 3D surfaces so even a rotated corner remains inside the viewport.
pub fn fitted_camera(surface: &Surface) -> Camera {
    let mut camera = Camera::fit(surface);
    let [x, y, z] = surface.extent;
    let longest = x.max(y).max(z);
    if longest > 0.0 && z >= longest * 0.05 {
        camera.zoom_by(longest / x.hypot(y).hypot(z));
    }
    camera
}

/// The boundary of a mesh as a small still picture filling `rect`, in the colours of a field, or
/// of its patches when there is none.
pub fn picture(
    painter: &egui::Painter,
    rect: egui::Rect,
    surface: &Surface,
    values: Option<&CellValues>,
) {
    let screen = [rect.width(), rect.height()];
    let mut camera = fitted_camera(surface);
    let [x, y, z] = surface.extent;
    if camera.yaw == 0.0 && z < x.max(y) * 0.05 {
        // Seen face on, a wide case can use the width: the camera fits it to the shorter side.
        let scale = (screen[0] / x).min(screen[1] / y);
        camera.zoom_by(scale * 2.0 * surface.radius / screen[0].min(screen[1]));
    }
    let kind = |patch: usize| surface.patches.get(patch).map_or("", |p| p.kind.as_str());
    let at = |[x, y]: [f32; 2]| Pos2::new(rect.min.x + x, rect.min.y + y);
    let mut mesh = Mesh::default();
    for triangle in camera.project(surface, screen, &[]) {
        let color = match values.and_then(|v| v.fraction(triangle.cell)) {
            Some(t) => {
                let [r, g, b] = fieldview::scale(t);
                shade(Color32::from_rgb(r, g, b), 0.85 + 0.15 * triangle.light)
            }
            None => shade(
                patch_color(kind(triangle.patch), triangle.patch),
                0.4 + 0.6 * triangle.light,
            ),
        };
        let first = mesh.vertices.len() as u32;
        for point in triangle.points {
            mesh.colored_vertex(at(point), color);
        }
        mesh.add_triangle(first, first + 1, first + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
    if values.is_some() {
        return;
    }
    for ([a, b], patch) in camera.borders(surface, screen, &[]) {
        if !is_closing(kind(patch)) {
            let stroke = Stroke::new(2.0, patch_color(kind(patch), patch));
            painter.line_segment([at(a), at(b)], stroke);
        }
    }
}

/// The pieces of a closed part that faces out, each in its colour, with their borders; the one `picked` has a thicker
/// one. Returns the piece under `pointer`.
pub fn pieces(
    painter: &egui::Painter,
    rect: egui::Rect,
    surface: &Surface,
    camera: &Camera,
    colors: &[Color32],
    (picked, accent, edge): (Option<usize>, Color32, Color32),
    pointer: Option<Pos2>,
) -> Option<usize> {
    let screen = [rect.width(), rect.height()];
    let at = |[x, y]: [f32; 2]| Pos2::new(rect.min.x + x, rect.min.y + y);
    let mut mesh = Mesh::default();
    let mut under = None;
    let mut seen = HashSet::new();
    for triangle in camera.project(surface, screen, &[]) {
        let color = colors.get(triangle.patch).copied().unwrap_or(edge);
        let points = triangle.points.map(at);
        // The surface faces out, so what turns its back is behind something: skipped, it cannot
        // show through where a long triangle spoils the order.
        let [a, b, c] = points;
        if (b - a).x * (c - a).y - (b - a).y * (c - a).x >= 0.0 {
            continue;
        }
        // The nearest comes last.
        if pointer.is_some_and(|p| inside(p, points)) {
            under = Some(triangle.patch);
        }
        let first = mesh.vertices.len() as u32;
        for point in points {
            mesh.colored_vertex(point, shade(color, 0.6 + 0.4 * triangle.light));
        }
        mesh.add_triangle(first, first + 1, first + 2);
        let [a, b, c] = triangle.points;
        seen.extend([edge_key(a, b), edge_key(b, c), edge_key(c, a)]);
    }
    painter.add(egui::Shape::mesh(mesh));
    for ([a, b], piece) in camera.borders(surface, screen, &[]) {
        // The borders on the far side stay hidden.
        if !seen.contains(&edge_key(a, b)) {
            continue;
        }
        let stroke = if picked == Some(piece) {
            Stroke::new(3.0, accent)
        } else {
            Stroke::new(1.0, edge)
        };
        painter.line_segment([at(a), at(b)], stroke);
    }
    under
}

/// An edge on the screen, whichever end comes first.
fn edge_key(a: [f32; 2], b: [f32; 2]) -> [[u32; 2]; 2] {
    let (a, b) = (a.map(f32::to_bits), b.map(f32::to_bits));
    if a <= b { [a, b] } else { [b, a] }
}

/// Whether `p` is in the triangle, whichever way it is wound.
fn inside(p: Pos2, [a, b, c]: [Pos2; 3]) -> bool {
    let side = |a: Pos2, b: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let sides = [side(a, b), side(b, c), side(c, a)];
    sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0)
}

impl Viewer {
    pub fn preview(surface: Surface) -> Self {
        let mut viewer = Self::new(surface);
        viewer.legend_open = false;
        viewer
    }

    pub fn new(surface: Surface) -> Self {
        let camera = fitted_camera(&surface);
        let visible = vec![true; surface.patches.len()];
        Self {
            surface,
            camera,
            visible,
            outlines: DEFAULT_CELL_EDGES.load(Ordering::Relaxed),
            field: None,
            time: None,
            values: None,
            archived: false,
            values_rx: None,
            paint: None,
            legend_open: true,
            player: Player::preferred(),
            requested: None,
            lines: false,
            arrows: false,
            flow: None,
            flow_rx: None,
            flow_requested: None,
            slice: false,
            slice_axis: 0,
            slice_pos: 0.5,
            case: None,
            case_rx: None,
            solid_values: None,
            solid_rx: None,
            solid_requested: None,
            section: None,
            section_rx: None,
            section_asked: None,
            picture_rect: egui::Rect::NOTHING,
            picture_rx: None,
            picture_note: None,
            picking: None,
        }
    }

    /// Lets the person click the edges of the part shown (`None`: back to just looking).
    pub fn pick_among(&mut self, edges: Option<Vec<FeatureEdge>>) {
        self.picking = edges.map(|edges| Picking {
            edges,
            chosen: Vec::new(),
            hover: None,
            clicked: None,
        });
    }

    /// The points to draw as chosen.
    pub fn set_chosen(&mut self, points: &[[f64; 3]]) {
        if let Some(picking) = &mut self.picking {
            picking.chosen = points.to_vec();
        }
    }

    /// The edge clicked since this was last asked.
    pub fn take_click(&mut self) -> Option<FeatureEdge> {
        self.picking.as_mut()?.clicked.take()
    }

    /// Puts another surface in place of this one and keeps the camera where it was, so a part
    /// being modelled does not jump back to its first view at every change.
    pub fn replace_surface(&mut self, surface: Surface) {
        self.visible = vec![true; surface.patches.len()];
        self.surface = surface;
    }

    /// Colours the surface with a field of the case (`None`: the colours of the patches), at a
    /// time (`None`: the latest written).
    pub fn colour_by(&mut self, field: Option<&str>, time: Option<&str>) {
        self.field = field.map(str::to_owned);
        self.time = time.map(str::to_owned);
    }

    /// Opens the section through the volume across `axis` (0 to 2), `at` (0 to 1) of the way
    /// through the mesh.
    pub fn show_slice(&mut self, axis: usize, at: f32) {
        self.slice = true;
        self.slice_axis = axis.min(2);
        self.slice_pos = if at.is_finite() {
            at.clamp(0.0, 1.0)
        } else {
            0.5
        };
    }

    /// Opens or shuts the choices over the picture, and says whether they were open. Shut, the
    /// colour scale stays.
    pub(crate) fn open_legend(&mut self, open: bool) -> bool {
        std::mem::replace(&mut self.legend_open, open)
    }

    /// Brings what is around a point of the mesh to the middle, `across` metres wide.
    pub fn look_near(&mut self, at: [f32; 3], across: f32) {
        self.camera.look_near(&self.surface, at, across);
    }

    /// Paints a number for each face of some walls on the surface (`None`: back to the field).
    pub fn paint(&mut self, paint: Option<FacePaint>) {
        self.paint = paint;
    }

    pub fn painted(&self) -> Option<&FacePaint> {
        self.paint.as_ref()
    }

    pub fn values(&self) -> Option<&Result<CellValues, String>> {
        self.values.as_ref()
    }

    pub(crate) fn saved_field(
        &mut self,
        item: Option<(std::path::PathBuf, vortia_mesh::cff::SavedFields, String)>,
        ctx: &egui::Context,
    ) {
        self.archived = item.is_some();
        self.values = None;
        self.values_rx = None;
        self.requested = None;
        self.field = None;
        if let Some((case, meta, name)) = item {
            let cells = self.surface.cells;
            let (tx, rx) = std::sync::mpsc::channel();
            self.values_rx = Some(rx);
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let read = meta
                    .scalar(&case, &name, cells)
                    .map_err(|e| e.to_string())
                    .and_then(|v| {
                        let data: Vec<f32> = v.into_iter().map(|x| x as f32).collect();
                        if data.iter().any(|x| !x.is_finite()) {
                            return Err(name.clone());
                        }
                        Ok(CellValues::new(
                            &name,
                            &meta.path.file_name().unwrap_or_default().to_string_lossy(),
                            "scalar",
                            data,
                        ))
                    });
                let _ = tx.send(read);
                repaint.request_repaint();
            });
        }
    }

    /// Takes a finished read, and starts the one the choices ask for if it is not the one held.
    fn sync_field(&mut self, ctx: &egui::Context, source: &Source) {
        if let Some(rx) = &self.values_rx
            && let Ok(read) = rx.try_recv()
        {
            self.values = Some(read);
            self.values_rx = None;
        }
        if self.archived {
            return;
        }
        let Some(name) = self.field.clone() else {
            self.values = None;
            self.values_rx = None;
            self.requested = None;
            return;
        };
        let time = self
            .time
            .clone()
            .or_else(|| source.times.last().cloned())
            .unwrap_or_else(|| "0".to_owned());
        let wanted = (name.clone(), time.clone());
        if self.requested.as_ref() != Some(&wanted) {
            let repaint = ctx.clone();
            // Another time of the same field leaves the last picture up until the new one is
            // read, so playing through the times does not flash the patches between frames.
            if self
                .requested
                .as_ref()
                .is_none_or(|(field, _)| *field != name)
            {
                self.values = None;
            }
            self.values_rx = Some(fieldview::spawn(
                source.dir.clone(),
                time,
                name,
                self.surface.cells,
                move || repaint.request_repaint(),
            ));
            self.requested = Some(wanted);
        }
        self.sync_flow(ctx, source);
        self.sync_section(ctx, source);
    }

    /// Takes a finished section, and starts the one the plane asks for. One is computed at a
    /// time, so dragging the plane asks for the latest place and not for every one on the way.
    fn sync_section(&mut self, ctx: &egui::Context, source: &Source) {
        if let Some(rx) = &self.case_rx
            && let Ok(read) = rx.try_recv()
        {
            match read {
                Ok(case) => self.case = Some(case),
                Err(message) => self.section = Some(Err(message)),
            }
            self.case_rx = None;
        }
        if let Some(rx) = &self.section_rx
            && let Ok(done) = rx.try_recv()
        {
            self.section = Some(done);
            self.section_rx = None;
        }
        if !(self.slice && self.field.is_some()) {
            self.camera.cut = None;
            self.section_asked = None;
            self.solid_values = None;
            self.solid_rx = None;
            self.solid_requested = None;
            return;
        }
        self.sync_solid(ctx, source);
        if self.case.is_none() && self.case_rx.is_none() && !matches!(self.section, Some(Err(_))) {
            let repaint = ctx.clone();
            self.case_rx = Some(section::load(source.dir.clone(), move || {
                repaint.request_repaint()
            }));
        }
        let wanted = (self.slice_axis, (self.slice_pos * 1000.0).round() as i32);
        if let Some(case) = self.case.clone()
            && self.section_rx.is_none()
            && self.section_asked != Some(wanted)
        {
            let repaint = ctx.clone();
            self.section_rx = Some(section::spawn(
                case,
                wanted.0,
                f64::from(wanted.1) / 1000.0,
                move || repaint.request_repaint(),
            ));
            self.section_asked = Some(wanted);
        }
        // The cut follows the section on show, so the plane and the half taken away agree.
        self.camera.cut = match &self.section {
            Some(Ok(s)) => Some(Cut {
                axis: s.axis,
                offset: s.offset,
            }),
            _ => None,
        };
    }

    /// Reads the field in the solid, when the case has one and the surface is coloured with it,
    /// and gives it and the fluid one colour scale.
    fn sync_solid(&mut self, ctx: &egui::Context, source: &Source) {
        if let Some(rx) = &self.solid_rx
            && let Ok(read) = rx.try_recv()
        {
            self.solid_values = Some(read);
            self.solid_rx = None;
        }
        let cells = self.case.as_ref().map_or(0, Loaded::solid_cells);
        let (Some(name), true) = (self.field.clone(), cells > 0) else {
            self.solid_values = None;
            self.solid_rx = None;
            self.solid_requested = None;
            return;
        };
        let time = self
            .time
            .clone()
            .or_else(|| source.times.last().cloned())
            .unwrap_or_else(|| "0".to_owned());
        let wanted = (name.clone(), time.clone());
        if self.solid_requested.as_ref() != Some(&wanted) {
            let repaint = ctx.clone();
            if self
                .solid_requested
                .as_ref()
                .is_none_or(|(field, _)| *field != name)
            {
                self.solid_values = None;
            }
            self.solid_rx = Some(fieldview::spawn_in(
                source.dir.clone(),
                Some("solid"),
                time,
                name,
                cells,
                move || repaint.request_repaint(),
            ));
            self.solid_requested = Some(wanted);
        }
        // One scale for both, so the body and the air around it read against each other.
        if let (Some(Ok(fluid)), Some(Ok(solid))) = (&mut self.values, &mut self.solid_values) {
            solid.share_range(fluid.range);
            fluid.share_range(solid.range);
        }
    }

    /// The cells the plane crosses, coloured with the field.
    fn draw_section(&self, painter: &egui::Painter, rect: egui::Rect, screen: [f32; 2]) {
        let (Some(Ok(section)), Some(Ok(values))) = (&self.section, &self.values) else {
            return;
        };
        if !self.slice {
            return;
        }
        let to_pixel = self.camera.pixel_projection(&self.surface, screen);
        let at = |p: [f32; 2]| Pos2::new(rect.min.x + p[0], rect.min.y + p[1]);
        let mut mesh = Mesh::default();
        let mut fill = |polygons: &[section::Polygon], values: &CellValues| {
            for polygon in polygons {
                let color = match values.fraction(polygon.cell) {
                    Some(t) => {
                        let [r, g, b] = fieldview::scale(t);
                        Color32::from_rgb(r, g, b)
                    }
                    None => Color32::from_rgb(0x55, 0x5b, 0x63),
                };
                let first = mesh.vertices.len() as u32;
                for p in &polygon.points {
                    mesh.colored_vertex(at(to_pixel(p)), color);
                }
                for k in 1..polygon.points.len().saturating_sub(1) as u32 {
                    mesh.add_triangle(first, first + k, first + k + 1);
                }
            }
        };
        fill(&section.polygons, values);
        if let Some(Ok(solid)) = &self.solid_values {
            fill(&section.solid, solid);
        }
        painter.add(egui::Shape::mesh(mesh));
        if self.outlines && section.polygons.len() <= MAX_OUTLINED_FACES {
            let ink = Stroke::new(0.75, Color32::from_black_alpha(110));
            for polygon in section.polygons.iter().chain(&section.solid) {
                let points: Vec<Pos2> = polygon.points.iter().map(|p| at(to_pixel(p))).collect();
                if points.len() >= 2 {
                    painter.add(egui::Shape::closed_line(points, ink));
                }
            }
        }
    }

    /// Takes a finished flow, and starts the one the choices ask for: lines or arrows wanted
    /// and a vector field on the surface.
    fn sync_flow(&mut self, ctx: &egui::Context, source: &Source) {
        if let Some(rx) = &self.flow_rx
            && let Ok(done) = rx.try_recv()
        {
            self.flow = Some(done);
            self.flow_rx = None;
        }
        let vector = matches!(&self.values, Some(Ok(v)) if v.kind == "vector");
        let wanted = match (&self.field, vector && (self.lines || self.arrows)) {
            (Some(name), true) => {
                let time = self
                    .time
                    .clone()
                    .or_else(|| source.times.last().cloned())
                    .unwrap_or_else(|| "0".to_owned());
                Some((name.clone(), time))
            }
            _ => None,
        };
        let Some(wanted) = wanted else {
            self.flow = None;
            self.flow_rx = None;
            self.flow_requested = None;
            return;
        };
        if self.flow_requested.as_ref() != Some(&wanted) {
            let repaint = ctx.clone();
            if self
                .flow_requested
                .as_ref()
                .is_none_or(|(field, _)| *field != wanted.0)
            {
                self.flow = None;
            }
            self.flow_rx = Some(flowlines::spawn(
                source.dir.clone(),
                wanted.1.clone(),
                wanted.0.clone(),
                move || repaint.request_repaint(),
            ));
            self.flow_requested = Some(wanted);
        }
    }

    /// Streamlines and arrows over the picture.
    fn draw_flow(&self, painter: &egui::Painter, rect: egui::Rect, screen: [f32; 2]) {
        let Some(Ok(flow)) = &self.flow else {
            return;
        };
        let to_pixel = self.camera.pixel_projection(&self.surface, screen);
        let at = |p: [f32; 2]| Pos2::new(rect.min.x + p[0], rect.min.y + p[1]);
        if self.lines {
            let halo = Stroke::new(2.6, Color32::from_black_alpha(90));
            let ink = Stroke::new(1.2, Color32::from_white_alpha(235));
            for line in &flow.lines {
                let points: Vec<Pos2> = line.points.iter().map(|p| at(to_pixel(p))).collect();
                painter.add(egui::Shape::line(points.clone(), halo));
                painter.add(egui::Shape::line(points, ink));
            }
        }
        if self.arrows {
            let reach = self.surface.radius * 0.01;
            // About one seed spacing, so neighbours do not run into each other.
            let arrow_size =
                (screen[0].min(screen[1]) * 0.9 * self.camera.zoom / 18.0 * 0.85).clamp(5.0, 24.0);
            for arrow in &flow.arrows {
                let tip = [
                    arrow.at[0] + arrow.direction[0] * reach,
                    arrow.at[1] + arrow.direction[1] * reach,
                    arrow.at[2] + arrow.direction[2] * reach,
                ];
                let (from, to) = (to_pixel(&arrow.at), to_pixel(&tip));
                let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
                let length = (dx * dx + dy * dy).sqrt();
                // An arrow pointing at the viewer is a dot, not a direction.
                if !length.is_finite() || length < 1e-6 {
                    continue;
                }
                let (ux, uy) = (dx / length, dy / length);
                let size = arrow_size;
                let head = [from[0] + ux * size, from[1] + uy * size];
                let [r, g, b] = fieldview::scale(flow.fraction(arrow.speed));
                let colour = Color32::from_rgb(r, g, b);
                let halo = Stroke::new(3.4, Color32::from_black_alpha(140));
                let ink = Stroke::new(1.8, colour);
                let wing = |sign: f32| {
                    at([
                        head[0] - ux * arrow_size * 0.35 - sign * uy * arrow_size * 0.22,
                        head[1] - uy * arrow_size * 0.35 + sign * ux * arrow_size * 0.22,
                    ])
                };
                for stroke in [halo, ink] {
                    painter.line_segment([at(from), at(head)], stroke);
                    painter.line_segment([at(head), wing(1.0)], stroke);
                    painter.line_segment([at(head), wing(-1.0)], stroke);
                }
            }
        }
    }

    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// Hides or shows a patch of the surface.
    pub fn set_visible(&mut self, patch: usize, visible: bool) {
        if let Some(slot) = self.visible.get_mut(patch) {
            *slot = visible;
        }
    }

    fn visible_faces(&self) -> usize {
        self.surface
            .patches
            .iter()
            .zip(&self.visible)
            .filter(|(_, shown)| **shown)
            .map(|(patch, _)| patch.faces)
            .sum()
    }

    /// The viewer and its list of patches, filling the room the ui has left.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        background: Color32,
        muted: Color32,
        radius: u8,
        source: &Source,
    ) {
        self.sync_field(&ui.ctx().clone(), source);
        // The picture takes all the room; the choices float over its corner.
        let room = ui.available_size();
        self.picture(ui, room, background, muted, radius);
        self.overlay(ui, muted, source);
    }

    /// The choices over the picture's top right corner: a pill that opens them, the panel
    /// under it, and the colour scale along the bottom while the panel is shut.
    fn overlay(&mut self, ui: &mut egui::Ui, muted: Color32, source: &Source) {
        let rect = self.picture_rect;
        let ctx = ui.ctx().clone();
        let p = crate::app::palette(&ctx);
        let id = ui.scope_id().with("viewer-overlay");
        let open = self.legend_open;
        let mut toggle = false;
        egui::Area::new(id.with("pill"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.right_top() + vec2(-GAP, GAP))
            .pivot(egui::Align2::RIGHT_TOP)
            .show(&ctx, |ui| toggle = display_pill(ui, &p, open));
        if open {
            let top = GAP + PILL + 8.0;
            let room = (rect.height() - top - GAP).max(120.0);
            egui::Area::new(id.with("panel"))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.right_top() + vec2(-GAP, top))
                .pivot(egui::Align2::RIGHT_TOP)
                .show(&ctx, |ui| {
                    // An area's room is what it took last frame, so ask for the picture's
                    // height or the scroll area inside would never grow past its first size.
                    ui.set_max_height(room);
                    floating(&p, 12.0).show(ui, |ui| {
                        ui.set_width(PANEL);
                        egui::ScrollArea::vertical()
                            .id_salt("viewer-legend")
                            .max_height(room - 28.0)
                            .show(ui, |ui| {
                                ui.set_width(PANEL - 16.0);
                                self.legend(ui, &p, muted, source);
                            });
                    });
                });
        }
        if toggle {
            self.legend_open = !self.legend_open;
        }
        // With the panel shut the colour scale still says what the colours mean. It sits above
        // the hint, which owns the bottom edge.
        let scale = match (&self.paint, &self.values) {
            (Some(paint), _) => Some((paint.name.clone(), paint.range())),
            (None, Some(Ok(values))) => Some((
                if values.kind == "vector" {
                    format!("{}, length", values.name)
                } else {
                    values.name.clone()
                },
                values.range,
            )),
            _ => None,
        };
        if !self.legend_open
            && let Some((what, range)) = scale
        {
            egui::Area::new(id.with("scale"))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.left_bottom() + vec2(GAP, -34.0))
                .pivot(egui::Align2::LEFT_BOTTOM)
                .show(&ctx, |ui| {
                    floating(&p, 10.0).show(ui, |ui| {
                        ui.set_width(SCALE);
                        scale_bar(ui, &what, range, muted);
                    });
                });
        }
    }

    fn picture(
        &mut self,
        ui: &mut egui::Ui,
        size: Vec2,
        background: Color32,
        muted: Color32,
        radius: u8,
    ) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        self.picture_rect = rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(radius), background);

        // The mouse: the primary button turns the surface, the others slide it, the wheel zooms.
        let drag = response.drag_delta();
        let pixels_per_radius =
            (rect.width().min(rect.height()) / 2.0 * self.camera.zoom * 0.9).max(1.0);
        if response.dragged_by(PointerButton::Primary) {
            let turn = 0.01 * crate::gestures::orbit_speed();
            self.camera.orbit(drag.x * turn, drag.y * turn);
        } else if response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
        {
            self.camera.pan[0] += drag.x / pixels_per_radius;
            self.camera.pan[1] -= drag.y / pixels_per_radius;
        }
        if response.hovered() {
            let gesture = crate::gestures::read(ui, 0.002);
            self.camera.pan[0] += gesture.pan.x / pixels_per_radius;
            self.camera.pan[1] -= gesture.pan.y / pixels_per_radius;
            if gesture.zoom != 1.0 {
                self.camera.zoom_by(gesture.zoom);
            }
        }
        if response.double_clicked() {
            self.camera = fitted_camera(&self.surface);
        }

        let screen = [rect.width(), rect.height()];
        let triangles = self.camera.project(&self.surface, screen, &self.visible);
        let mut mesh = Mesh::default();
        mesh.reserve_triangles(triangles.len());
        mesh.reserve_vertices(triangles.len().saturating_mul(3));
        // The wall of the paint each patch is, when it is one.
        let wall_of: Vec<Option<usize>> = self
            .surface
            .patches
            .iter()
            .map(|patch| self.paint.as_ref().and_then(|p| p.wall_index(&patch.name)))
            .collect();
        for triangle in &triangles {
            let color = if let Some(paint) = &self.paint {
                let fraction = wall_of
                    .get(triangle.patch)
                    .copied()
                    .flatten()
                    .and_then(|wall| paint.fraction(wall, triangle.face));
                match fraction {
                    Some(t) => {
                        let [r, g, b] = fieldview::scale(t);
                        shade(Color32::from_rgb(r, g, b), 0.85 + 0.15 * triangle.light)
                    }
                    None => shade(Color32::from_rgb(0x55, 0x5b, 0x63), triangle.light),
                }
            } else {
                match &self.values {
                    Some(Ok(values)) => match values.fraction(triangle.cell) {
                        Some(t) => {
                            let [r, g, b] = fieldview::scale(t);
                            // A light touch of shading: the colour is the information.
                            shade(Color32::from_rgb(r, g, b), 0.85 + 0.15 * triangle.light)
                        }
                        None => Color32::from_rgb(0x55, 0x5b, 0x63),
                    },
                    _ => {
                        let kind = self
                            .surface
                            .patches
                            .get(triangle.patch)
                            .map_or("", |p| p.kind.as_str());
                        shade(patch_color(kind, triangle.patch), triangle.light)
                    }
                }
            };
            let first = mesh.vertices.len() as u32;
            for [x, y] in triangle.points {
                mesh.colored_vertex(Pos2::new(rect.min.x + x, rect.min.y + y), color);
            }
            mesh.add_triangle(first, first + 1, first + 2);
        }
        painter.add(egui::Shape::mesh(mesh));
        self.draw_section(&painter, rect, screen);

        // The borders of the patches, in the colour of the patch: a wall seen edge on is a line.
        // The patches that close the domain come first, so they never cover the others.
        let borders = self.camera.borders(&self.surface, screen, &self.visible);
        for closing in [true, false] {
            for ([a, b], patch) in &borders {
                let kind = self
                    .surface
                    .patches
                    .get(*patch)
                    .map_or("", |p| p.kind.as_str());
                if is_closing(kind) != closing {
                    continue;
                }
                let width = if closing { 1.0 } else { 2.5 };
                painter.line_segment(
                    [
                        Pos2::new(rect.min.x + a[0], rect.min.y + a[1]),
                        Pos2::new(rect.min.x + b[0], rect.min.y + b[1]),
                    ],
                    Stroke::new(width, patch_color(kind, *patch)),
                );
            }
        }
        if self.outlines && self.visible_faces() <= MAX_OUTLINED_FACES {
            let ink = Stroke::new(0.75, Color32::from_black_alpha(110));
            for [a, b] in self.camera.outlines(&self.surface, screen, &self.visible) {
                painter.line_segment(
                    [
                        Pos2::new(rect.min.x + a[0], rect.min.y + a[1]),
                        Pos2::new(rect.min.x + b[0], rect.min.y + b[1]),
                    ],
                    ink,
                );
            }
        }

        self.draw_flow(&painter, rect, screen);
        self.pick_edges(ui, &response, &painter, rect, screen);

        let mut note = trf(
            "{} faces  ·  drag to turn, right-drag to slide, wheel to zoom, double-click to reset",
            &[&self.surface.face_count()],
        );
        if self.surface.truncated {
            note.push_str(tr("  ·  the mesh is larger than the viewer shows"));
        }
        // A short hint fits beside the controls. Keep the full instructions
        // in a tooltip on narrow views.
        if self.picture_rx.is_none() {
            let width = rect.width() - 24.0 - if self.legend_open { PANEL + 36.0 } else { 0.0 };
            let font = egui::FontId::proportional(11.0);
            let mut hint = painter.layout_no_wrap(note.clone(), font.clone(), muted);
            if hint.size().x > width {
                hint = painter.layout_no_wrap(
                    tr("Drag to rotate · Double-click to fit").into(),
                    font,
                    muted,
                );
                response.on_hover_text(note);
            }
            if hint.size().x <= width {
                let pos = Pos2::new(rect.left() + 12.0, rect.bottom() - 10.0 - hint.size().y);
                painter.rect_filled(
                    egui::Rect::from_min_size(pos, hint.size()).expand(4.0),
                    4,
                    background,
                );
                painter.galley(pos, hint, muted);
            }
        }
    }

    /// While the person picks edges: draws the ones that can be picked, finds the one under the
    /// pointer and keeps the one clicked.
    fn pick_edges(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        painter: &egui::Painter,
        rect: egui::Rect,
        screen: [f32; 2],
    ) {
        let Some(picking) = &mut self.picking else {
            return;
        };
        let project = self.camera.pixel_projection(&self.surface, screen);
        let to_screen = |p: &[f64; 3]| project(&[p[0] as f32, p[1] as f32, p[2] as f32]);
        let towards = self.camera.towards().map(f64::from);
        let on = |p: [f32; 2]| Pos2::new(rect.min.x + p[0], rect.min.y + p[1]);
        picking.hover = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|_| response.hovered())
            .and_then(|at| {
                edgepick::nearest(
                    &picking.edges,
                    to_screen,
                    &towards,
                    [at.x - rect.min.x, at.y - rect.min.y],
                    PICK_REACH,
                )
            });
        if response.clicked()
            && let Some(edge) = picking.hover.and_then(|n| picking.edges.get(n))
        {
            picking.clicked = Some(edge.clone());
        }
        let loose = Stroke::new(1.5, Color32::from_rgb(0x8F, 0xB8, 0xFF));
        let chosen = Stroke::new(3.5, Color32::from_rgb(0xF2, 0xA6, 0x3B));
        let hover = Stroke::new(3.5, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        for (n, edge) in picking.edges.iter().enumerate() {
            if !edge.faces(&towards) {
                continue;
            }
            let is_chosen = picking.chosen.iter().any(|p| edge.distance(p) < 1.0e-4);
            let stroke = if picking.hover == Some(n) {
                hover
            } else if is_chosen {
                chosen
            } else {
                loose
            };
            painter.line_segment([on(to_screen(&edge.a)), on(to_screen(&edge.b))], stroke);
        }
    }

    /// The choice of field and time, and the colour scale of the field read.
    fn field_choices(&mut self, ui: &mut egui::Ui, p: &Palette, muted: Color32, source: &Source) {
        if self.archived {
            if let Some(Ok(v)) = &self.values {
                scale_bar(ui, &v.name, v.range, muted);
            }
            return;
        }
        if let Some(paint) = &self.paint {
            scale_bar(ui, &paint.name, paint.range(), muted);
            ui.add_space(6.0);
            if ui.button(tr("Back to the field")).clicked() {
                self.paint = None;
            }
            ui.add_space(8.0);
        }
        ui.label(caption(tr("Colour by"), muted));
        ui.add_space(4.0);
        let current = self.field.clone();
        let width = ui.available_width();
        egui::ComboBox::from_id_salt("viewer-field")
            .width(width)
            .selected_text(current.as_deref().unwrap_or(tr("Patches")))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.field, None, tr("Patches"));
                // A file with a space in its name (a copy of another) is not a field.
                for name in source.fields.iter().filter(|n| !n.contains(' ')) {
                    ui.selectable_value(&mut self.field, Some(name.clone()), name);
                }
            });
        if self.field.is_none() {
            return;
        }
        let shown = self
            .time
            .clone()
            .or_else(|| source.times.last().cloned())
            .unwrap_or_else(|| "0".to_owned());
        ui.add_space(4.0);
        egui::ComboBox::from_id_salt("viewer-time")
            .width(width)
            .selected_text(trf("Time {}", &[&shown]))
            .show_ui(ui, |ui| {
                for time in source.times.iter().rev() {
                    ui.selectable_value(&mut self.time, Some(time.clone()), time);
                }
            });
        self.time_player(ui, p, source, &shown);
        ui.add_space(8.0);
        match &self.values {
            Some(Ok(values)) => {
                let what = if values.kind == "vector" {
                    format!("{}, length", values.name)
                } else {
                    values.name.clone()
                };
                scale_bar(ui, &what, values.range, muted);
                let vector = values.kind == "vector";
                self.slice_controls(ui, muted);
                if vector {
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.lines, tr("Streamlines"));
                    ui.checkbox(&mut self.arrows, tr("Arrows"));
                    match &self.flow {
                        Some(Err(message)) => {
                            ui.label(egui::RichText::new(message).size(11.0).color(muted));
                        }
                        None if self.lines || self.arrows => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(egui::RichText::new(tr("Following…")).color(muted));
                            });
                        }
                        _ => {}
                    }
                }
            }
            Some(Err(message)) => {
                ui.label(egui::RichText::new(message).size(11.0).color(muted));
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(tr("Reading…")).color(muted));
                });
            }
        }
    }

    /// Whether something of the picture is still being read from the disk.
    pub(crate) fn reading(&self) -> bool {
        self.values_rx.is_some() || self.flow_rx.is_some() || self.solid_rx.is_some()
    }

    /// The player over the times the solver wrote, when it wrote more than one. It moves on
    /// only when the picture of the last time has been read, so a slow disk slows the playback
    /// down and does not make it skip.
    fn time_player(&mut self, ui: &mut egui::Ui, p: &Palette, source: &Source, shown: &str) {
        let frames = source.times.len();
        if frames < 2 {
            return;
        }
        ui.add_space(8.0);
        let at = source
            .times
            .iter()
            .position(|t| t == shown)
            .unwrap_or(frames - 1);
        if !self.player.playing {
            self.player.frame = at;
        }
        let ready = !self.reading();
        let dt = ui.input(|i| i.stable_dt);
        let mut moved = self.player.tick_loaded(dt, frames, ready);
        let label = source
            .times
            .get(self.player.frame)
            .map_or_else(String::new, |t| trf("Time {}", &[t]));
        moved |= player::bar(ui, p, &mut self.player, frames, &label);
        if moved {
            self.time = source.times.get(self.player.frame).cloned();
        }
    }

    /// The slice: whether, along which axis, and where.
    fn slice_controls(&mut self, ui: &mut egui::Ui, muted: Color32) {
        ui.add_space(10.0);
        ui.checkbox(&mut self.slice, tr("Slice"));
        if !self.slice {
            return;
        }
        ui.add_space(4.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
        ui.horizontal(|ui| {
            for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                let button = egui::Button::selectable(self.slice_axis == axis, name);
                if ui.add_sized([width, 26.0], button).clicked() {
                    self.slice_axis = axis;
                }
            }
        });
        rail_slider(ui, &mut self.slice_pos);
        match &self.section {
            Some(Ok(s)) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{} = {}",
                        ["x", "y", "z"].get(s.axis).copied().unwrap_or("?"),
                        fieldview::label(s.offset)
                    ))
                    .monospace()
                    .size(11.0)
                    .color(muted),
                );
            }
            Some(Err(message)) => {
                ui.label(egui::RichText::new(message).size(11.0).color(muted));
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(tr("Cutting…")).color(muted));
                });
            }
        }
    }

    /// "Save picture" and what came of the last one.
    fn picture_button(&mut self, ui: &mut egui::Ui, muted: Color32, source: &Source) {
        if let Some(rx) = &self.picture_rx
            && let Ok(done) = rx.try_recv()
        {
            self.picture_note = Some(done);
            self.picture_rx = None;
        }
        let waiting = self.picture_rx.is_some();
        let ready = !waiting && !source.dir.as_os_str().is_empty();
        let button = egui::Button::new(tr("Save picture"));
        if ui
            .add_enabled_ui(ready, |ui| {
                ui.add_sized([ui.available_width(), 28.0], button)
            })
            .inner
            .clicked()
        {
            let time = self
                .time
                .clone()
                .or_else(|| source.times.last().cloned())
                .unwrap_or_else(|| "mesh".to_owned());
            let what = match (&self.paint, &self.field) {
                (Some(paint), _) => paint.name.replace(' ', "-").to_lowercase(),
                (None, field) => field.clone().unwrap_or_else(|| "patches".to_owned()),
            };
            let path = crate::picture::path_for(&source.dir, &what, &time);
            self.picture_note = None;
            // Repaint first: the picture is taken from the frame after this one, without the hint.
            self.picture_rx = Some(crate::picture::request(
                ui.ctx(),
                self.picture_rect,
                path,
                source.dir.clone(),
            ));
        }
        if let Some((ok, message)) = &self.picture_note {
            let color = if *ok {
                muted
            } else {
                Color32::from_rgb(0xe0, 0x5b, 0x5b)
            };
            ui.label(
                egui::RichText::new(message.as_str())
                    .size(11.0)
                    .color(color),
            );
        }
    }

    fn legend(&mut self, ui: &mut egui::Ui, p: &Palette, muted: Color32, source: &Source) {
        self.field_choices(ui, p, muted, source);
        ui.add_space(10.0);
        if self.surface.face_count() <= MAX_OUTLINED_FACES {
            ui.checkbox(&mut self.outlines, tr("Cell edges"));
            ui.add_space(6.0);
        }
        self.picture_button(ui, muted, source);
        ui.add_space(12.0);
        ui.label(caption(tr("Patches"), muted));
        for (index, (patch, shown)) in self
            .surface
            .patches
            .iter()
            .zip(self.visible.iter_mut())
            .enumerate()
        {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (swatch, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                ui.painter().rect_filled(
                    swatch,
                    CornerRadius::same(3),
                    patch_color(&patch.kind, index),
                );
                ui.checkbox(shown, &patch.name);
            });
            ui.add_space(-4.0);
            ui.label(
                egui::RichText::new(trf("{}  ·  Faces {}", &[&patch.kind, &patch.faces]))
                    .size(11.0)
                    .color(muted),
            );
        }
    }
}

/// A section's title in the display panel.
fn caption(text: &str, muted: Color32) -> egui::RichText {
    egui::RichText::new(text).size(11.0).strong().color(muted)
}

/// The frame of what floats over the picture: the raised surface, a hairline, rounded.
fn floating(p: &Palette, margin: f32) -> egui::Frame {
    egui::Frame::NONE
        .fill(for_egui::color(p.surface_raised))
        .stroke(Stroke::new(1.0, for_egui::color(p.border_subtle)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(margin as i8))
}

/// The pill over the picture's corner that opens and shuts the display panel; true when it was
/// pressed this frame.
fn display_pill(ui: &mut egui::Ui, p: &Palette, open: bool) -> bool {
    let mut pressed = false;
    egui::Frame::NONE
        .fill(for_egui::color(p.surface_raised))
        .stroke(Stroke::new(1.0, for_egui::color(p.border_subtle)))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(4, 4))
        .show(ui, |ui| {
            let label = if open { tr("Hide") } else { tr("Display") };
            let ink = for_egui::color(if open { p.accent_text } else { p.text_primary });
            let galley = ui.painter().layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(13.0),
                ink,
            );
            let width = 12.0 + 18.0 + 6.0 + galley.size().x + 14.0;
            let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, label));
            let painter = ui.painter();
            if open {
                painter.rect_filled(rect, 15.0, for_egui::color(p.accent_subtle));
            } else if response.hovered() {
                painter.rect_filled(rect, 15.0, for_egui::color(p.control_bg_hover));
            }
            if let Some(glyph) = icons::get("layers") {
                let at = egui::Rect::from_center_size(
                    Pos2::new(rect.left() + 12.0 + 9.0, rect.center().y),
                    Vec2::splat(18.0),
                );
                icons::suite::paint_color_tool(
                    painter,
                    at,
                    glyph,
                    ink,
                    for_egui::color(p.accent_default),
                );
            }
            painter.galley(
                Pos2::new(
                    rect.left() + 12.0 + 18.0 + 6.0,
                    rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                ink,
            );
            pressed = response.clicked();
        });
    pressed
}

/// Where along a rail that starts at `from` and is `span` long a pointer at `x` stands, 0 to 1.
fn rail_value(x: f32, from: f32, span: f32) -> f32 {
    ((x - from) / span.max(1.0)).clamp(0.0, 1.0)
}

/// NDL's capsule slider over 0 to 1, as wide as the panel.
fn rail_slider(ui: &mut egui::Ui, value: &mut f32) {
    const HEIGHT: f32 = 22.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click_and_drag());
    let travel = rect.shrink2(vec2(Capsule::overhang(HEIGHT), 0.0));
    if (response.dragged() || response.clicked())
        && let Some(at) = response.interact_pointer_pos()
    {
        *value = rail_value(at.x, travel.left(), travel.width());
    }
    Capsule::new(travel, *value)
        .height(HEIGHT)
        .paint(ui, &response);
}

/// The colour scale as a bar, with the range under it.
fn scale_bar(ui: &mut egui::Ui, what: &str, range: Option<(f32, f32)>, muted: Color32) {
    let Some((low, high)) = range else {
        ui.label(
            egui::RichText::new(tr("No finite values."))
                .size(11.0)
                .color(muted),
        );
        return;
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
    let mut mesh = Mesh::default();
    const STEPS: usize = 24;
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        let x = rect.min.x + rect.width() * t;
        let [r, g, b] = fieldview::scale(t);
        let color = Color32::from_rgb(r, g, b);
        mesh.colored_vertex(Pos2::new(x, rect.min.y), color);
        mesh.colored_vertex(Pos2::new(x, rect.max.y), color);
    }
    for step in 0..STEPS as u32 {
        let i = step * 2;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(fieldview::label(low))
                .monospace()
                .size(11.0)
                .color(muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(fieldview::label(high))
                    .monospace()
                    .size(11.0)
                    .color(muted),
            );
        });
    });
    ui.label(egui::RichText::new(what).size(11.0).color(muted));
}

fn shade(color: Color32, light: f32) -> Color32 {
    let light = light.clamp(0.0, 1.0);
    let scale = |channel: u8| (f32::from(channel) * light).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(scale(color.r()), scale(color.g()), scale(color.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_keeps_rotated_box_corners_inside_the_canvas() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../vortia-mesh/tests/cff/hex.cas.h5");
        let (_, surface) = crate::stlview::load(&path).unwrap();
        let mut viewer = Viewer::preview(surface);
        assert!(!viewer.legend_open);
        for size in [[340.0, 680.0], [760.0, 360.0]] {
            for _ in 0..12 {
                let tris = viewer
                    .camera
                    .project(&viewer.surface, size, &viewer.visible);
                assert!(!tris.is_empty());
                for t in tris {
                    for [x, y] in t.points {
                        assert!(x >= 0.0 && y >= 0.0 && x <= size[0] && y <= size[1]);
                    }
                }
                viewer.camera.orbit(0.47, 0.07);
            }
        }
    }

    #[test]
    fn shading_darkens_and_never_overflows() {
        let c = Color32::from_rgb(200, 100, 50);
        assert_eq!(shade(c, 1.0), c);
        assert_eq!(shade(c, 0.5), Color32::from_rgb(100, 50, 25));
        assert_eq!(shade(c, 7.0), c);
        assert_eq!(shade(c, f32::NAN.max(-1.0)), Color32::BLACK);
    }

    #[test]
    fn a_pointer_on_the_rail_reads_as_a_place_from_one_end_to_the_other() {
        assert_eq!(rail_value(8.0, 8.0, 100.0), 0.0);
        assert_eq!(rail_value(58.0, 8.0, 100.0), 0.5);
        assert_eq!(rail_value(-40.0, 8.0, 100.0), 0.0);
        assert_eq!(rail_value(900.0, 8.0, 100.0), 1.0);
        // A rail with no length still answers with a number in range.
        assert!((0.0..=1.0).contains(&rail_value(10.0, 8.0, 0.0)));
    }

    #[test]
    fn the_display_pill_and_the_slice_rail_draw_in_both_themes_and_change_nothing_unasked() {
        use nodalia_theme::{Accent, Mode};
        for mode in [Mode::Light, Mode::Dark] {
            let p = mode.palette_with(Accent::Vortia);
            let ctx = egui::Context::default();
            for open in [false, true] {
                let mut at = 0.4_f32;
                for _ in 0..2 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        assert!(!display_pill(ui, &p, open));
                        rail_slider(ui, &mut at);
                    });
                    out.textures_delta.clear();
                }
                assert_eq!(at, 0.4);
            }
        }
    }

    #[test]
    fn closing_patches_are_grey_and_the_others_take_turns() {
        assert_eq!(patch_color("empty", 0), patch_color("wedge", 5));
        assert_ne!(patch_color("patch", 0), patch_color("patch", 1));
        assert_eq!(patch_color("wall", 0), patch_color("wall", PALETTE.len()));
    }
}
