// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of a case: what is calculated fills it, and everything else floats over it in
//! islands. A row along the top has the kind of study and the steps of the job, from the
//! geometry to the results; the island on the left has what a step works with, the ones on the
//! right the form or the figures picked there, and the one at the bottom the times and the plots.

use eframe::egui::{self, Color32, Context, FontId, Id, Pos2, Rect, RichText, Sense, Vec2, vec2};
use nodalia_theme::engineering::{self as eng, Look, chart, layout, mode, steps};
use nodalia_theme::{Palette, for_egui, icons, space};
use vortia_mesh::check::MeshReport;

use super::results::{self, Card, Slot};
use super::shell::{Cmd, Selection};
use super::{
    CaseView, Tab, Tone, conditions_tab, convergence_card, file_tab, grouped, muted, scientific,
    settings_tab, shell, status_label, tone_colors,
};
use crate::fieldview;
use crate::i18n::{tr, trf};
use crate::numerics::File;
use crate::residuals::Residuals;
use crate::viewer::{Dress, Layer, Source, Viewer};

const GAP: f32 = layout::GAP;
/// The island on the left, and the ones on the right with figures and with a form.
const LEFT: f32 = 248.0;
const FIGURES: f32 = 300.0;
const FORM: f32 = 430.0;
/// The one on the right in the other kinds of study: rows of a name and a number.
const ROWS: f32 = 332.0;
/// The room of the mode selector in the top row.
const MODE: f32 = 196.0;
/// The times' row and the plots of the island at the bottom.
pub(super) const TIMES: f32 = 44.0;
const PLOTS: f32 = 176.0;
/// A window lower than this keeps the times and leaves the plots out.
const LOW: f32 = 560.0;

/// A kind of study: what the selector at the start of the top row changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Fluids,
    Structures,
    Heat,
    Stress,
    Solids,
    Tools,
}

impl Mode {
    pub(super) const ALL: [Mode; 6] = [
        Mode::Fluids,
        Mode::Structures,
        Mode::Heat,
        Mode::Stress,
        Mode::Solids,
        Mode::Tools,
    ];

    pub(super) fn entry(self) -> mode::Entry<'static> {
        let (icon, name, line) = match self {
            Mode::Fluids => (
                "module-flow",
                tr("Fluids"),
                tr("How air, water and gases move"),
            ),
            Mode::Structures => (
                "module-structures",
                tr("Structures"),
                tr("Beams, frames and trusses"),
            ),
            Mode::Heat => ("module-heat", tr("Heat"), tr("Temperatures in a solid")),
            Mode::Stress => (
                "module-stress",
                tr("Stress"),
                tr("Plates and flat sections"),
            ),
            Mode::Solids => (
                "module-tetrahedron",
                tr("Solids"),
                tr("Parts in three dimensions"),
            ),
            Mode::Tools => ("module-notebook", tr("Tools"), tr("Quick calculations")),
        };
        mode::Entry { icon, name, line }
    }

    pub(super) fn command(self) -> Cmd {
        Cmd::Mode(self)
    }

    /// What starts a study of this kind, whatever was left of an earlier one.
    pub(super) fn new_study(self) -> Cmd {
        match self {
            Mode::Fluids => Cmd::New,
            Mode::Structures => Cmd::Structures,
            Mode::Heat => Cmd::Heat,
            Mode::Stress => Cmd::Stress,
            Mode::Solids => Cmd::Solids,
            Mode::Tools => Cmd::Tools,
        }
    }
}

/// The mode selector and the steps bar, in one row. Returns the kind of study and the step asked
/// for.
pub(super) fn top_row(
    ui: &mut egui::Ui,
    look: &Look,
    row: Rect,
    current: Mode,
    list: &[steps::Step],
    open: usize,
) -> (Option<Mode>, Option<usize>) {
    let (picked, rest) = mode_island(ui, look, row, current);
    (picked, steps::bar(ui, look, rest, list, open))
}

/// The mode selector at the left of `row`. Returns the kind of study asked for and what is left
/// of the row.
pub(super) fn mode_island(
    ui: &mut egui::Ui,
    look: &Look,
    row: Rect,
    current: Mode,
) -> (Option<Mode>, Rect) {
    let entries = Mode::ALL.map(Mode::entry);
    let name = entries
        .iter()
        .map(|e| mode::row_width(ui, e.name))
        .fold(0.0, f32::max);
    let width = name.clamp(MODE.min(row.width() * 0.25), MODE);
    let (left, right) = (
        Rect::from_min_size(row.min, vec2(width, row.height())),
        Rect::from_min_max(Pos2::new(row.left() + width + GAP, row.top()), row.max),
    );
    let picked = mode::island(
        ui,
        look,
        left,
        &mode::Selector {
            label: tr("Kind of study"),
            modes: &entries,
            selected: Mode::ALL.iter().position(|m| *m == current).unwrap_or(0),
        },
    )
    .and_then(|i| Mode::ALL.get(i).copied())
    .filter(|m| *m != current);
    (picked, right)
}

/// What the top row says on a page without steps: its name, a line under it, and `end` at the
/// right of the row.
pub(super) fn title_island(
    ui: &mut egui::Ui,
    look: &Look,
    room: Rect,
    (name, line): (&str, &str),
    end: impl FnOnce(&mut egui::Ui),
) {
    full_island(ui, look, "title", room, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            end(ui);
            ui.add_space(8.0);
            let p = &look.palette;
            let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, name));
            let painter = ui.painter();
            let words = |text: &str, font: FontId, ink: Color32| {
                let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
                job.wrap =
                    egui::text::TextWrapping::truncate_at_width((rect.width() - 8.0).max(24.0));
                painter.layout_job(job)
            };
            let ink = for_egui::color(p.text_primary);
            let name = words(name, eng::panel_title(), ink);
            let line = words(line, eng::caption(), muted(p));
            let height = name.size().y + 2.0 + line.size().y;
            let at = Pos2::new(rect.left() + 8.0, rect.center().y - height / 2.0);
            let under = at + vec2(0.0, name.size().y + 2.0);
            painter.galley(at, name, ink);
            painter.galley(under, line, ink);
        });
    });
}

/// A step of a flow study.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Geometry,
    Mesh,
    Physics,
    Calculation,
    Results,
}

impl Step {
    pub(super) const ALL: [Step; 5] = [
        Step::Geometry,
        Step::Mesh,
        Step::Physics,
        Step::Calculation,
        Step::Results,
    ];

    fn name(self) -> &'static str {
        match self {
            Step::Geometry => tr("Geometry"),
            Step::Mesh => tr("Mesh"),
            Step::Physics => tr("Physics"),
            Step::Calculation => tr("Calculation"),
            Step::Results => tr("Results"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Step::Geometry => "flow-boundary",
            Step::Mesh => "flow-mesh",
            Step::Physics => "flow-material",
            Step::Calculation => "flow-solve",
            Step::Results => "flow-contour",
        }
    }

    /// The view a step opens on.
    pub(super) fn first(self) -> Tab {
        match self {
            Step::Geometry => Tab::Geometry,
            Step::Mesh => Tab::Mesh,
            Step::Physics => Tab::Conditions,
            Step::Calculation => Tab::Run,
            Step::Results => Tab::Results,
        }
    }

    pub(super) fn of(tab: Tab) -> Step {
        match tab {
            Tab::Geometry => Step::Geometry,
            Tab::Mesh => Step::Mesh,
            Tab::Conditions | Tab::Fluid | Tab::Turbulence | Tab::Transport => Step::Physics,
            Tab::Run | Tab::Settings | Tab::Numerics | Tab::Schemes => Step::Calculation,
            Tab::Results => Step::Results,
        }
    }

    /// How the step stands in this case, in a few words.
    fn standing(self, case: &CaseView) -> (steps::State, String) {
        use steps::State::{Attention, Done, Running, Waiting};
        let summary = case.summary.as_ref();
        let mesh = summary.and_then(|s| s.mesh.as_ref());
        match self {
            Step::Geometry => match mesh {
                Some(Ok(m)) => (Done, trf("{} patches", &[&m.patches.len()])),
                Some(Err(_)) => (Attention, tr("Cannot be read").into()),
                None => (Waiting, String::new()),
            },
            Step::Mesh => match mesh {
                Some(Ok(m)) => (Done, trf("{} cells", &[&grouped(m.cells)])),
                Some(Err(_)) => (Attention, tr("Cannot be read").into()),
                None if summary.is_some() => (Waiting, tr("No mesh yet").into()),
                None => (Waiting, String::new()),
            },
            Step::Physics => {
                if case.pending_edits() {
                    (Attention, tr("Changes not saved").into())
                } else if summary.is_some_and(|s| !s.fields.is_empty()) {
                    (Done, case.application.clone().unwrap_or_default())
                } else {
                    (Waiting, String::new())
                }
            }
            Step::Calculation => {
                use crate::session::Outcome;
                let (text, _) = shell::run_state(case);
                let written = summary.and_then(|s| s.times.last()).filter(|t| *t != "0");
                match (&case.outcome, written) {
                    _ if case.running() => (Running, text),
                    (Some(Outcome::Failed(_)), _) => (Attention, text),
                    (Some(Outcome::Done), _) => (Done, text),
                    (_, Some(last)) => (Done, trf("Written up to {}", &[last])),
                    _ => (Waiting, text),
                }
            }
            Step::Results => {
                let times = summary
                    .map(|s| s.times.iter().filter(|t| *t != "0").count())
                    .unwrap_or_default();
                match times {
                    0 => (Waiting, tr("None yet").into()),
                    1 => (Done, tr("1 time").into()),
                    n => (Done, trf("{} times", &[&n])),
                }
            }
        }
    }
}

/// What the window keeps while a case is open.
#[derive(Default)]
pub(super) struct Bench {
    /// What Results shows on the right: an analysis, or the key figures when there is none.
    pub(super) card: Option<Card>,
    /// How good the mesh is, worked out the first time its step is opened.
    quality: Slot<MeshReport>,
    /// The residuals of an earlier run were looked for.
    pub(super) residuals_read: bool,
    residual_view: chart::ChartView,
    line_view: chart::ChartView,
    /// What the limits of the colour scale say while they are typed.
    limits: [String; 2],
    limits_of: Option<(f32, f32)>,
}

impl Bench {
    /// What was worked out on the case before a run is worked out again.
    pub(super) fn run_ended(&mut self) {
        self.quality = Slot::default();
        self.residuals_read = true;
    }
}

/// What the island on the right holds, which says how wide it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Figures,
    Form,
    Rows,
}

impl Side {
    /// Its width in a window of this width.
    fn width(self, window: f32) -> f32 {
        let (width, share) = match self {
            Side::Figures => (FIGURES, 0.28),
            Side::Form => (FORM, 0.42),
            Side::Rows => (ROWS, 0.34),
        };
        width.min(window * share).max(236.0)
    }
}

/// Where everything goes in a window with `area` free under its title.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Plan {
    pub(super) row: Rect,
    /// The most the islands at the sides may take.
    pub(super) left: Rect,
    pub(super) right: Rect,
    pub(super) bottom: Option<Rect>,
    pub(super) status: Rect,
    /// Under the top row, over the status bar: what the picture fills.
    pub(super) full: Rect,
    /// What the islands leave free, where the picture is fitted.
    pub(super) clear: Rect,
}

pub(super) fn plan(area: Rect, side: Side, bottom: f32) -> Plan {
    let area = Rect::from_min_max(
        Pos2::new(area.left() + GAP, area.top()),
        Pos2::new(area.right() - GAP, area.bottom() - GAP),
    );
    let row = Rect::from_min_size(area.min, vec2(area.width(), steps::HEIGHT));
    let status = Rect::from_min_max(
        Pos2::new(area.left(), area.bottom() - layout::STATUS_BAR),
        area.max,
    );
    let middle = Rect::from_min_max(
        Pos2::new(area.left(), row.bottom() + GAP),
        Pos2::new(area.right(), status.top() - GAP),
    );
    let left_width = LEFT.min(area.width() * 0.24).max(196.0);
    let right_width = side.width(area.width());
    let left = Rect::from_min_size(middle.min, vec2(left_width, middle.height()));
    let right = Rect::from_min_max(
        Pos2::new(middle.right() - right_width, middle.top()),
        middle.max,
    );
    let (from, to) = (left.right() + GAP, right.left() - GAP);
    let bottom = (bottom > 0.0).then(|| {
        Rect::from_min_max(
            Pos2::new(from, middle.bottom() - bottom),
            Pos2::new(to, middle.bottom()),
        )
    });
    let clear = Rect::from_min_max(
        Pos2::new(from, middle.top()),
        Pos2::new(to, bottom.map_or(middle.bottom(), |b| b.top() - GAP)),
    )
    .shrink2(vec2(10.0, 6.0));
    Plan {
        row,
        left,
        right,
        bottom,
        status,
        full: Rect::from_min_max(
            Pos2::new(area.left() - GAP, row.bottom() + GAP),
            Pos2::new(area.right() + GAP, status.top() - GAP),
        ),
        clear,
    }
}

/// An island in the top of `room`, as tall as what is in it and never taller than the room.
/// Returns what it took.
pub(super) fn island<R>(
    ui: &mut egui::Ui,
    look: &Look,
    id: &str,
    room: Rect,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Rect {
    let frame = eng::island(look);
    let id = Id::NULL.with(("vortia-island", id));
    // The picture is under it: the pointer stops here.
    if let Some(last) = ui.data(|d| d.get_temp::<Rect>(id)) {
        ui.interact(
            last.intersect(room),
            id.with("ground"),
            Sense::click_and_drag(),
        );
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let inner = room.height() - frame.total_margin().sum().y;
    let shown = frame.show(&mut child, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt(id.with("scroll"))
            .auto_shrink([false, true])
            .max_height(inner)
            .show(ui, |ui| add(ui));
    });
    let rect = shown.response.rect;
    ui.data_mut(|d| d.insert_temp(id, rect));
    #[cfg(test)]
    super::shell::tests::note_island(ui.ctx(), rect);
    rect
}

/// An island that takes all of `room`.
pub(super) fn full_island(
    ui: &mut egui::Ui,
    look: &Look,
    id: &str,
    room: Rect,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui.interact(
        room,
        Id::NULL.with(("vortia-island", id, "ground")),
        Sense::click_and_drag(),
    );
    #[cfg(test)]
    super::shell::tests::note_island(ui.ctx(), room);
    let frame = eng::island(look);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(room));
    frame.show(&mut child, |ui| {
        ui.set_min_size(ui.available_size());
        add(ui);
    });
}

/// The whole window of a case under its title. Returns what it asked the app to do.
pub(super) fn show(
    ui: &mut egui::Ui,
    ctx: &Context,
    look: &Look,
    case: &mut CaseView,
) -> Option<Cmd> {
    let p = look.palette;
    let area = ui.available_rect_before_wrap();
    let mut command = None;
    case.ensure_viewer(ctx);
    case.ensure_conditions(ctx);
    case.read_residuals();
    let source = source(case);
    follow(case, ctx, &source);

    let step = Step::of(case.tab);
    let side = match case.tab {
        Tab::Results if case.bench.card.is_none() => Side::Figures,
        Tab::Geometry | Tab::Mesh => Side::Figures,
        _ => Side::Form,
    };
    let low = area.height() < LOW;
    let times = if step == Step::Results && source.times.len() > 1 {
        TIMES
    } else {
        0.0
    };
    let plots = match step {
        Step::Results if !low && (case.results.axis().is_some() || !case.residuals.is_empty()) => {
            PLOTS
        }
        Step::Calculation if !low => PLOTS,
        _ => 0.0,
    };
    let bottom = times + plots;
    let bottom = if bottom > 0.0 { bottom + 12.0 } else { 0.0 };
    let plan = plan(area, side, bottom);

    // What is calculated, under everything.
    let dress = match step {
        Step::Geometry | Step::Physics => Dress::Patches,
        Step::Mesh => Dress::Mesh,
        Step::Calculation if source.times.iter().all(|t| t == "0") => Dress::Patches,
        Step::Calculation | Step::Results => Dress::Field,
    };
    let picked = match &mut case.viewer {
        Some(Ok(viewer)) => {
            viewer.pick(match &case.selection {
                Selection::Patch(name) => Some(name),
                _ => None,
            });
            let hit = viewer.stage(ui, (plan.full, plan.clear), dress, &p, &source);
            Some(hit.and_then(|i| viewer.patches().get(i).map(|p| p.name.clone())))
        }
        other => {
            let failed = match other {
                Some(Err(message)) => Some(message.as_str()),
                _ => None,
            };
            no_picture(ui, &p, plan.clear, case.summary.as_ref(), failed);
            None
        }
    };
    if let Some(Some(name)) = picked
        && matches!(step, Step::Geometry | Step::Mesh | Step::Physics)
    {
        if step == Step::Mesh {
            case.tab = Tab::Geometry;
        }
        case.selection = Selection::Patch(name);
    }

    // The steps.
    let standing = Step::ALL.map(|s| s.standing(case));
    let list: Vec<steps::Step> = Step::ALL
        .iter()
        .zip(&standing)
        .map(|(s, (state, detail))| steps::Step {
            icon: s.icon(),
            name: s.name(),
            detail,
            state: *state,
        })
        .collect();
    let open = Step::ALL.iter().position(|s| *s == step).unwrap_or(0);
    let (mode, asked) = top_row(ui, look, plan.row, Mode::Fluids, &list, open);
    if let Some(mode) = mode {
        command = Some(mode.command());
    }
    if let Some(next) = asked.and_then(|i| Step::ALL.get(i)) {
        case.go(next.first());
    }

    // The islands.
    island(ui, look, "left", plan.left, |ui| match step {
        Step::Geometry => geometry_list(ui, look, case),
        Step::Mesh => mesh_list(ui, look, case),
        Step::Physics => physics_list(ui, look, case),
        Step::Calculation => {
            if let Some(asked) = calculation_list(ui, look, case) {
                command = Some(asked);
            }
        }
        Step::Results => results_list(ui, look, case, &source),
    });
    right(ui, ctx, look, case, plan.right);
    if let Some(room) = plan.bottom {
        full_island(ui, look, "bottom", room, |ui| {
            bottom_island(ui, look, case, &source, times > 0.0, plots > 0.0);
        });
    }
    full_island_status(ui, look, plan.status, case);
    command
}

/// Where the case's fields are, for the viewer.
fn source(case: &CaseView) -> Source {
    let summary = case.summary.as_ref();
    Source {
        dir: case.dir.clone(),
        times: summary.map(|s| s.times.clone()).unwrap_or_default(),
        fields: summary.map(|s| s.fields.clone()).unwrap_or_default(),
    }
}

/// Keeps what is measured on the field and the time that are drawn.
fn follow(case: &mut CaseView, ctx: &Context, source: &Source) {
    let step = Step::of(case.tab);
    if step != Step::Results && step != Step::Calculation {
        return;
    }
    let Some(Ok(viewer)) = &mut case.viewer else {
        return;
    };
    if viewer.field().is_none() {
        let wanted = ["U", "p", "T"]
            .iter()
            .find(|f| source.fields.iter().any(|n| n == *f))
            .map(|f| (*f).to_owned())
            .or_else(|| source.fields.first().cloned());
        if let Some(field) = wanted {
            viewer.set_field(&field);
        }
    }
    if step != Step::Results {
        return;
    }
    case.results.update(&case.dir, ctx);
    // While it plays, what is measured waits: it is worked out for the time it stops at.
    if !viewer.is_playing() {
        let time = viewer
            .time()
            .map(str::to_owned)
            .or_else(|| source.times.last().cloned());
        if let (Some(field), Some(time)) = (viewer.field().map(str::to_owned), time) {
            case.results.look_at(&time, &field);
        }
    }
    viewer.marks = if case.bench.card == Some(Card::Probe) {
        case.results.mark().into_iter().collect()
    } else {
        Vec::new()
    };
}

fn no_picture(
    ui: &mut egui::Ui,
    p: &Palette,
    clear: Rect,
    summary: Option<&crate::summary::Summary>,
    failed: Option<&str>,
) {
    let room = Rect::from_center_size(clear.center(), vec2(clear.width().min(420.0), 90.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| match (summary, failed) {
            (Some(s), _) if s.mesh.is_none() => {
                ui.label(RichText::new(tr("The case has no mesh yet.")).font(eng::panel_title()));
                ui.label(
                    RichText::new(tr("Run its mesher, or open a case that has one."))
                        .color(muted(p)),
                );
            }
            (_, Some(message)) => {
                ui.colored_label(for_egui::color(p.status_danger_fg), message);
            }
            _ => {
                ui.spinner();
                ui.label(RichText::new(tr("Reading the mesh…")).color(muted(p)));
            }
        },
    );
}

// --- Rows ------------------------------------------------------------------------------------

/// What a row of the island on the left has at its end.
pub(super) enum End<'a> {
    Nothing,
    /// An eye, open or shut.
    Eye(bool),
    Text(&'a str),
}

/// What a click on a row asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    Nothing,
    Row,
    Eye,
}

/// How a row starts.
pub(super) enum Sign<'a> {
    /// A drafting drawing.
    Drawing(&'a str),
    /// The colour of a patch.
    Colour(Color32),
    /// Only the name.
    Nothing,
}

/// A row: its sign, its name, a line under it when there is something to say, and its end.
pub(super) fn row(
    ui: &mut egui::Ui,
    look: &Look,
    sign: &Sign,
    name: &str,
    line: &str,
    selected: bool,
    end: &End,
) -> Hit {
    full_row(ui, look, sign, name, line, selected, end).1
}

/// The same row, with its response, for one that opens a menu.
pub(super) fn full_row(
    ui: &mut egui::Ui,
    look: &Look,
    sign: &Sign,
    name: &str,
    line: &str,
    selected: bool,
    end: &End,
) -> (egui::Response, Hit) {
    let p = &look.palette;
    let height = if line.is_empty() { 32.0 } else { 42.0 };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, selected, name.to_owned())
    });
    let mut hit = if response.clicked() {
        Hit::Row
    } else {
        Hit::Nothing
    };
    let painter = ui.painter().clone();
    if selected {
        painter.rect_filled(rect, layout::ROW_RADIUS, for_egui::color(p.accent_subtle));
    } else if response.hovered() {
        painter.rect_filled(
            rect,
            layout::ROW_RADIUS,
            for_egui::color(p.control_bg_hover).gamma_multiply(0.7),
        );
    }
    let off = matches!(end, End::Eye(false));
    let at = Pos2::new(rect.left() + 20.0, rect.center().y);
    match sign {
        Sign::Drawing(icon) => {
            let place = Rect::from_center_size(at, Vec2::splat(22.0));
            let faded = if off {
                let mut painter = painter.clone();
                painter.multiply_opacity(0.45);
                painter
            } else {
                painter.clone()
            };
            if !eng::paint_drafting(&faded, place, look, icon)
                && let Some(icon) = icons::get(icon)
            {
                let ink = for_egui::color(p.text_secondary);
                icons::suite::paint_tool(&faded, place.shrink(2.0), icon, ink, ink);
            }
        }
        Sign::Colour(colour) => {
            let colour = if off {
                colour.gamma_multiply(0.35)
            } else {
                *colour
            };
            painter.rect_filled(Rect::from_center_size(at, Vec2::splat(12.0)), 4.0, colour);
        }
        Sign::Nothing => {}
    }
    let mut right = rect.right() - 8.0;
    match end {
        End::Nothing => {}
        End::Eye(open) => {
            let place = Rect::from_center_size(
                Pos2::new(rect.right() - 18.0, rect.center().y),
                Vec2::splat(26.0),
            );
            let eye = ui.interact(place, response.id.with("eye"), Sense::click());
            let label = if *open { tr("Hide") } else { tr("Show") };
            eye.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    *open,
                    format!("{label}: {name}"),
                )
            });
            if eye.hovered() {
                painter.rect_filled(place, 6.0, for_egui::color(p.control_bg_hover));
            }
            if eye.clicked() {
                hit = Hit::Eye;
            }
            let ink = for_egui::color(if *open {
                p.text_secondary
            } else {
                p.text_disabled
            });
            if let Some(icon) = icons::get(if *open { "view" } else { "eye-off" }) {
                icons::suite::paint_tool(&painter, place.shrink(5.0), icon, ink, ink);
            }
            right = place.left() - 4.0;
        }
        End::Text(text) => {
            let text = painter.layout_no_wrap((*text).to_owned(), eng::value_font(), muted(p));
            right -= text.size().x;
            painter.galley(
                Pos2::new(right, rect.center().y - text.size().y / 2.0),
                text,
                Color32::PLACEHOLDER,
            );
            right -= 6.0;
        }
    }
    let left = rect.left()
        + if matches!(sign, Sign::Nothing) {
            12.0
        } else {
            40.0
        };
    let ink = for_egui::color(if off {
        p.text_secondary
    } else {
        p.text_primary
    });
    let one_line = |text: &str, font: FontId, colour: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(20.0));
        painter.layout_job(job)
    };
    let title = one_line(name, eng::body(), ink);
    if line.is_empty() {
        painter.galley(
            Pos2::new(left, rect.center().y - title.size().y / 2.0),
            title,
            ink,
        );
    } else {
        let under = one_line(line, eng::caption(), muted(p));
        let top = rect.center().y - (title.size().y + under.size().y) / 2.0;
        let middle = top + title.size().y;
        painter.galley(Pos2::new(left, top), title, ink);
        painter.galley(Pos2::new(left, middle), under, ink);
    }
    (response, hit)
}

/// The name over a group of rows.
pub(super) fn heading(ui: &mut egui::Ui, look: &Look, text: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(text)
                .font(eng::caption())
                .color(muted(&look.palette)),
        );
    });
    ui.add_space(2.0);
}

/// A figure: its name at the left and its value at the right.
pub(super) fn figure(ui: &mut egui::Ui, look: &Look, name: &str, value: &str) {
    let ink = for_egui::color(look.palette.text_primary);
    figure_in(ui, look, name, value, ink);
}

/// A figure whose value has a colour that says something.
pub(super) fn figure_in(ui: &mut egui::Ui, look: &Look, name: &str, value: &str, ink: Color32) {
    let p = &look.palette;
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {value}"))
    });
    let painter = ui.painter();
    let line = |text: &str, font: FontId, ink: Color32, room: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(24.0));
        painter.layout_job(job)
    };
    let value = line(value, eng::value_font(), ink, rect.width() * 0.66);
    let left = rect.left() + 4.0;
    let right = rect.right() - 4.0 - value.size().x;
    let name = line(name, eng::body(), muted(p), right - 10.0 - left);
    let middle = |text: &egui::Galley| rect.center().y - text.size().y / 2.0;
    painter.galley(Pos2::new(left, middle(&name)), name, ink);
    painter.galley(Pos2::new(right, middle(&value)), value, ink);
}

pub(super) fn note(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let words = RichText::new(text).font(eng::caption()).color(muted(p));
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| ui.add(egui::Label::new(words).wrap()));
}

// --- The island on the left ------------------------------------------------------------------

/// The patches of the mesh, each with its colour on the picture and its eye.
fn geometry_list(ui: &mut egui::Ui, look: &Look, case: &mut CaseView) {
    eng::panel_header(ui, look, tr("Patches"), |_| {});
    ui.spacing_mut().item_spacing.y = 1.0;
    if let Some(solid) = case.summary.as_ref().and_then(|s| s.solid.as_ref()) {
        let cells = trf("{} cells", &[&grouped(solid.cells)]);
        let on = case.selection == Selection::Solid;
        let sign = Sign::Drawing("flow-material");
        if row(ui, look, &sign, tr("Solid"), &cells, on, &End::Nothing) == Hit::Row {
            case.selection = Selection::Solid;
        }
    }
    let Some(Ok(viewer)) = &mut case.viewer else {
        note(
            ui,
            &look.palette,
            tr("They are listed once the mesh is read."),
        );
        return;
    };
    let patches: Vec<(String, String, Color32)> = viewer
        .patches()
        .iter()
        .enumerate()
        .map(|(i, patch)| {
            (
                patch.name.clone(),
                patch.kind.clone(),
                crate::viewer::patch_color(&patch.kind, i),
            )
        })
        .collect();
    for (i, (name, kind, colour)) in patches.iter().enumerate() {
        let on = case.selection == Selection::Patch(name.clone());
        let end = End::Eye(viewer.is_visible(i));
        match row(ui, look, &Sign::Colour(*colour), name, kind, on, &end) {
            Hit::Row => case.selection = Selection::Patch(name.clone()),
            Hit::Eye => viewer.set_visible(i, !viewer.is_visible(i)),
            Hit::Nothing => {}
        }
    }
}

fn mesh_list(ui: &mut egui::Ui, look: &Look, case: &mut CaseView) {
    eng::panel_header(ui, look, tr("Mesh"), |_| {});
    if let Some(Ok(mesh)) = case.summary.as_ref().and_then(|s| s.mesh.as_ref()) {
        figure(ui, look, tr("Cells"), &grouped(mesh.cells));
        figure(ui, look, tr("Faces"), &grouped(mesh.faces));
        figure(ui, look, tr("Points"), &grouped(mesh.points));
        figure(ui, look, tr("Patches"), &mesh.patches.len().to_string());
    }
    let Some(Ok(viewer)) = &mut case.viewer else {
        return;
    };
    heading(ui, look, tr("In the view"));
    let edges = viewer.layer(Layer::MeshEdges);
    let sign = Sign::Drawing("flow-mesh");
    if row(
        ui,
        look,
        &sign,
        tr("Cell edges"),
        "",
        false,
        &End::Eye(*edges),
    ) != Hit::Nothing
    {
        *edges = !*edges;
    }
}

/// The dictionaries of `constant` that describe the physics, with the view that edits each.
const PHYSICS: [(&str, &str, Tab, File); 3] = [
    ("flow-material", "Fluid", Tab::Fluid, File::Fluid),
    (
        "flow-turbulence",
        "Turbulence",
        Tab::Turbulence,
        File::Turbulence,
    ),
    (
        "flow-viscosity",
        "Viscosity",
        Tab::Transport,
        File::Transport,
    ),
];

fn physics_list(ui: &mut egui::Ui, look: &Look, case: &mut CaseView) {
    eng::panel_header(ui, look, tr("Physics"), |_| {});
    ui.spacing_mut().item_spacing.y = 1.0;
    let edited: Vec<File> = case.edited_files().map(|(file, _)| file).collect();
    for (icon, name, tab, file) in PHYSICS {
        let there = case
            .summary
            .as_ref()
            .is_some_and(|s| s.constant.iter().any(|n| n == file.name()));
        let line = if edited.contains(&file) {
            tr("Changes not saved")
        } else {
            ""
        };
        if there
            && row(
                ui,
                look,
                &Sign::Drawing(icon),
                tr(name),
                line,
                case.tab == tab,
                &End::Nothing,
            ) == Hit::Row
        {
            case.go(tab);
        }
    }
    heading(ui, look, tr("Boundary conditions"));
    let fields = case
        .summary
        .as_ref()
        .map(|s| s.fields.clone())
        .unwrap_or_default();
    let open = case
        .conditions
        .as_ref()
        .and_then(|c| c.current.as_ref().ok())
        .map(|c| c.field.clone())
        .or_else(|| case.conditions_field.clone());
    let edited = case.edited_field().map(|f| f.field.clone());
    for field in &fields {
        let on = case.tab == Tab::Conditions && open.as_ref() == Some(field);
        let end = if edited.as_ref() == Some(field) {
            End::Text("•")
        } else {
            End::Nothing
        };
        let said = fieldview::field_name(field);
        let (name, line) = match said {
            Some(said) => (said, field.as_str()),
            None => (field.as_str(), ""),
        };
        if row(ui, look, &Sign::Drawing("flow-inlet"), name, line, on, &end) == Hit::Row {
            case.go(Tab::Conditions);
            case.open_conditions(field);
        }
    }
}

/// Running the case and what a run takes. Returns what it asked the app to do.
fn calculation_list(ui: &mut egui::Ui, look: &Look, case: &mut CaseView) -> Option<Cmd> {
    let mut command = None;
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Calculation"), |_| {});
    let running = case.running();
    let paused = case.session.as_ref().is_some_and(|s| s.is_paused());
    let width = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if running {
            let half = (width - 6.0) / 2.0;
            let word = if paused { tr("Resume") } else { tr("Pause") };
            ui.add_enabled_ui(!case.stopping, |ui| {
                if ui
                    .add_sized([half, 34.0], egui::Button::new(word))
                    .clicked()
                {
                    command = Some(Cmd::Pause);
                }
                if ui
                    .add_sized([half, 34.0], egui::Button::new(tr("Stop")))
                    .clicked()
                {
                    command = Some(Cmd::Stop);
                }
            });
        } else {
            let run = egui::Button::new(
                RichText::new(tr("Run"))
                    .font(eng::panel_title())
                    .color(for_egui::color(p.text_on_accent)),
            )
            .fill(for_egui::color(p.accent_default));
            if ui.add_sized([width, 34.0], run).clicked() {
                command = Some(Cmd::Run);
            }
        }
    });
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.y = 1.0;
    let (state, _) = shell::run_state(case);
    for (icon, name, line, tab) in [
        ("flow-solve", tr("Run"), state.as_str(), Tab::Run),
        ("settings", tr("Run settings"), "", Tab::Settings),
        ("flow-residuals", tr("Solver numbers"), "", Tab::Numerics),
        ("flow-schemes", tr("Schemes"), "", Tab::Schemes),
    ] {
        let sign = Sign::Drawing(icon);
        if row(ui, look, &sign, name, line, case.tab == tab, &End::Nothing) == Hit::Row {
            case.go(tab);
        }
    }
    command
}

/// The analyses of the results, in the order they are offered.
const ANALYSES: [(&str, &str, Card); 9] = [
    ("flow-report", "Overview", Card::Overview),
    ("flow-outlet", "Openings", Card::Openings),
    ("flow-wall", "Walls", Card::Walls),
    ("flow-forces", "Forces", Card::Forces),
    ("flow-probe-point", "Probes", Card::Probe),
    ("flow-profile", "Line", Card::Line),
    ("flow-slice", "Section", Card::Section),
    ("flow-isosurface", "Surface", Card::Surface),
    ("flow-compare", "Compare", Card::Compare),
];

/// What is drawn over the case and what can be measured on it.
fn results_list(ui: &mut egui::Ui, look: &Look, case: &mut CaseView, source: &Source) {
    let p = look.palette;
    eng::panel_header(ui, look, tr("In the view"), |_| {});
    ui.spacing_mut().item_spacing.y = 1.0;
    let Some(Ok(viewer)) = &mut case.viewer else {
        note(ui, &p, tr("Reading the mesh…"));
        return;
    };
    if source.times.is_empty() {
        note(ui, &p, tr("The case has no results yet. Run it first."));
        return;
    }
    let field = viewer.field().unwrap_or_default().to_owned();
    let shown = fieldview::field_name(&field).map_or(field.clone(), str::to_owned);
    let flows = source.fields.iter().any(|f| f == "U");
    let flat = viewer.is_flat();
    let layers = [
        (
            Layer::Contours,
            "flow-contour",
            tr("Contours"),
            shown.as_str(),
            true,
        ),
        (
            Layer::Streamlines,
            "flow-streamlines",
            tr("Streamlines"),
            "",
            flows,
        ),
        (Layer::Arrows, "flow-vectors", tr("Arrows"), "", flows),
        (Layer::Slice, "flow-slice", tr("Slice"), "", !flat),
        (Layer::FieldEdges, "flow-mesh", tr("Cell edges"), "", true),
    ];
    for (layer, icon, name, line, there) in layers {
        if !there {
            continue;
        }
        let on = viewer.layer(layer);
        if row(
            ui,
            look,
            &Sign::Drawing(icon),
            name,
            line,
            false,
            &End::Eye(*on),
        ) != Hit::Nothing
        {
            *on = !*on;
        }
        if layer == Layer::Slice && *viewer.layer(Layer::Slice) {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 8.0);
                    viewer.slice_panel(ui, muted(&p));
                });
            });
        }
    }
    if let Some(message) = viewer.flow_trouble() {
        note(ui, &p, message);
    }
    heading(ui, look, tr("Measure"));
    let mut asked = None;
    let width = ((ui.available_width() - 8.0) / 3.0).floor();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        for three in ANALYSES.chunks(3) {
            ui.horizontal(|ui| {
                for (icon, name, card) in three {
                    let on = case.bench.card == Some(*card);
                    if tile(ui, look, width, icon, tr(name), on).clicked() {
                        asked = Some((*card, on));
                    }
                }
            });
        }
    });
    if let Some((card, on)) = asked {
        case.bench.card = (!on).then_some(card);
    }
    heading(ui, look, tr("Keep"));
    if row(
        ui,
        look,
        &Sign::Drawing("flow-report"),
        tr("Save report"),
        "",
        false,
        &End::Nothing,
    ) == Hit::Row
    {
        case.results.ask_for_report();
        case.bench.card = Some(Card::Overview);
    }
    if row(
        ui,
        look,
        &Sign::Drawing("camera"),
        tr("Save picture"),
        "",
        false,
        &End::Nothing,
    ) == Hit::Row
    {
        viewer.save_picture(ui.ctx(), source);
    }
    if let Some((ok, message)) = viewer.picture_said() {
        let tone = if ok {
            p.status_success_fg
        } else {
            p.status_danger_fg
        };
        ui.label(
            RichText::new(message)
                .font(eng::caption())
                .color(for_egui::color(tone)),
        );
    }
}

/// A tile with a drawing over its name.
fn tile(
    ui: &mut egui::Ui,
    look: &Look,
    width: f32,
    icon: &str,
    name: &str,
    on: bool,
) -> egui::Response {
    let p = &look.palette;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name.to_owned()));
    let painter = ui.painter();
    let fill = if on {
        for_egui::color(p.accent_subtle)
    } else if response.hovered() {
        for_egui::color(p.control_bg_hover)
    } else {
        for_egui::color(p.surface_sunken)
    };
    painter.rect_filled(rect, layout::ROW_RADIUS + 1.0, fill);
    let place = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.top() + 22.0),
        Vec2::splat(26.0),
    );
    eng::paint_drafting(painter, place, look, icon);
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        eng::caption(),
        for_egui::color(p.text_primary),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 6.0);
    let text = painter.layout_job(job);
    painter.galley(
        Pos2::new(
            rect.center().x - text.size().x / 2.0,
            rect.bottom() - 7.0 - text.size().y,
        ),
        text,
        Color32::PLACEHOLDER,
    );
    response
}

// --- The islands on the right ----------------------------------------------------------------

fn right(ui: &mut egui::Ui, ctx: &Context, look: &Look, case: &mut CaseView, room: Rect) {
    let p = look.palette;
    match case.tab {
        Tab::Geometry => {
            island(ui, look, "patch", room, |ui| picked_part(ui, look, case));
        }
        Tab::Mesh => {
            island(ui, look, "quality", room, |ui| quality(ui, ctx, look, case));
        }
        Tab::Run => {
            island(ui, look, "run", room, |ui| run_panel(ui, look, case));
        }
        Tab::Settings => {
            island(ui, look, "settings", room, |ui| {
                eng::panel_header(ui, look, tr("Run settings"), |_| {});
                inset(ui, |ui| settings_tab(ui, &p, case));
            });
        }
        Tab::Conditions => form(ui, look, "conditions", room, |ui| {
            let title = case
                .conditions
                .as_ref()
                .and_then(|c| c.current.as_ref().ok())
                .and_then(|c| fieldview::field_name(&c.field))
                .unwrap_or(tr("Boundary conditions"));
            eng::panel_header(ui, look, title, |_| {});
            inset(ui, |ui| conditions_tab(ui, &p, case));
        }),
        Tab::Fluid | Tab::Turbulence | Tab::Transport | Tab::Numerics | Tab::Schemes => {
            let (title, file) = match case.tab {
                Tab::Fluid => (tr("Fluid"), File::Fluid),
                Tab::Turbulence => (tr("Turbulence"), File::Turbulence),
                Tab::Transport => (tr("Viscosity"), File::Transport),
                Tab::Numerics => (tr("Solver numbers"), File::Solution),
                _ => (tr("Schemes"), File::Schemes),
            };
            form(ui, look, "file", room, |ui| {
                eng::panel_header(ui, look, title, |_| {});
                inset(ui, |ui| file_tab(ui, &p, case, file));
            });
        }
        Tab::Results => match case.bench.card {
            Some(card) => {
                let mut shut = false;
                island(ui, look, "analysis", room, |ui| {
                    let name = ANALYSES
                        .iter()
                        .find(|(_, _, c)| *c == card)
                        .map_or("", |(_, name, _)| tr(name));
                    eng::panel_header(ui, look, name, |ui| {
                        shut = eng::status_toggle(ui, look, "close", tr("Close"), false).clicked();
                    });
                    inset(ui, |ui| {
                        results::analysis(ui, &p, &case.dir, &mut case.results, card);
                        ui.add_space(8.0);
                    });
                });
                if shut {
                    case.bench.card = None;
                }
            }
            None => {
                let used = island(ui, look, "figures", room, |ui| key_figures(ui, look, case));
                let rest = room.with_min_y(used.bottom() + GAP);
                if rest.height() > 120.0
                    && let Some(Ok(viewer)) = &mut case.viewer
                {
                    let fields = case
                        .summary
                        .as_ref()
                        .map(|s| s.fields.clone())
                        .unwrap_or_default();
                    island(ui, look, "contours", rest, |ui| {
                        contours(ui, look, viewer, &fields, &mut case.bench);
                    });
                }
            }
        },
    }
}

/// An island with a form that has a scroll of its own: as tall as the room.
fn form(ui: &mut egui::Ui, look: &Look, id: &str, room: Rect, add: impl FnOnce(&mut egui::Ui)) {
    full_island(ui, look, id, room, add);
}

fn inset(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, add);
}

fn picked_part(ui: &mut egui::Ui, look: &Look, case: &CaseView) {
    let title = match &case.selection {
        Selection::Patch(name) => name.as_str(),
        Selection::Solid => tr("Solid"),
        Selection::Nothing => tr("Case"),
    };
    eng::panel_header(ui, look, title, |_| {});
    let Some(summary) = &case.summary else {
        note(ui, &look.palette, tr("Reading the case…"));
        return;
    };
    match &case.selection {
        Selection::Patch(name) => shell::patch_properties(ui, look, summary, name),
        Selection::Solid => shell::solid_properties(ui, look, summary),
        Selection::Nothing => {
            if let Some(Ok(viewer)) = &case.viewer {
                let size = viewer.extent();
                for (axis, length) in ["X", "Y", "Z"].iter().zip(size) {
                    let value = format!("{} m", fieldview::label(length));
                    figure(ui, look, &trf("Size in {}", &[axis]), &value);
                }
            }
            shell::case_properties(ui, look, summary);
        }
    }
}

/// How good the mesh is for the solver.
fn quality(ui: &mut egui::Ui, ctx: &Context, look: &Look, case: &mut CaseView) {
    let p = &look.palette;
    let slot = &mut case.bench.quality;
    if slot.is_idle() && matches!(case.viewer, Some(Ok(_))) {
        let dir = case.dir.clone();
        *slot = results::spawn(ctx, move || {
            let case = vortia_post::Case::open(&dir).map_err(|e| e.to_string())?;
            Ok(vortia_mesh::check::check(case.mesh(), case.geometry()))
        });
    }
    slot.poll();
    let badge = match slot {
        Slot::Done(Ok(r)) if r.failed_checks().is_empty() => Some((tr("Good"), Tone::Success)),
        Slot::Done(Ok(r)) if r.unsolvable().is_empty() => Some((tr("Usable"), Tone::Warning)),
        Slot::Done(Ok(_)) => Some((tr("Not usable"), Tone::Danger)),
        _ => None,
    };
    eng::panel_header(ui, look, tr("Quality"), |ui| {
        if let Some((text, tone)) = badge {
            pill(ui, p, text, tone);
        }
    });
    match slot {
        Slot::Done(Ok(r)) => {
            let degrees = |v: f64| format!("{v:.1}°");
            if let Some(angle) = &r.non_orthogonality {
                figure(
                    ui,
                    look,
                    tr("Largest non-orthogonality"),
                    &degrees(angle.max),
                );
                figure(ui, look, tr("Mean non-orthogonality"), &degrees(angle.mean));
            }
            if let Some(skew) = &r.skewness {
                let value = format!("{:.2}", skew.max);
                figure(ui, look, tr("Largest skewness"), &value);
            }
            if let Some(volume) = &r.volume {
                let value = scientific(Some(volume.min));
                figure(ui, look, tr("Smallest cell (m³)"), &value);
                let value = scientific(Some(volume.max));
                figure(ui, look, tr("Largest cell (m³)"), &value);
            }
            for said in r.failed_checks() {
                note(ui, p, &said);
            }
        }
        Slot::Done(Err(message)) => {
            ui.colored_label(for_egui::color(p.status_danger_fg), message.as_str());
        }
        _ => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(tr("Checking the mesh…")).color(muted(p)));
            });
        }
    }
}

/// A word on a tone, as tall as the word asks for.
fn pill(ui: &mut egui::Ui, p: &Palette, text: &str, tone: Tone) {
    let (ink, fill) = tone_colors(p, tone);
    let text = ui
        .painter()
        .layout_no_wrap(text.to_owned(), eng::caption(), ink);
    let (rect, _) = ui.allocate_exact_size(text.size() + vec2(18.0, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
    ui.painter().galley(rect.min + vec2(9.0, 3.0), text, ink);
}

/// The run: what stops it from starting, how it converges, what it conserves and what it says.
fn run_panel(ui: &mut egui::Ui, look: &Look, case: &CaseView) {
    use crate::session::Outcome;
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Run"), |_| {});
    inset(ui, |ui| {
        let outcome = case.outcome.as_ref().map(|outcome| match outcome {
            Outcome::Failed(message) => (p.status_danger_fg, message.as_str()),
            Outcome::Stopped => (
                p.status_warning_fg,
                tr("The run was stopped; what was written before stays in the case."),
            ),
            Outcome::Done => (p.status_success_fg, tr("The run finished.")),
        });
        if let Some((tone, text)) = outcome {
            ui.colored_label(for_egui::color(tone), text);
            ui.add_space(space::SM);
        }
        shell::pending_edits(ui, p, case);
        convergence_card(ui, p, case.report.as_ref());
        ui.add_space(space::MD);
        shell::residual_notes(ui, p, &case.residuals, &case.dir);
        shell::balance_card(
            ui,
            p,
            case.summary.as_ref().and_then(|s| s.balance.as_ref()),
        );
        ui.add_space(space::MD);
        shell::run_log(ui, p, case);
    });
}

/// The figures a flow is judged by.
fn key_figures(ui: &mut egui::Ui, look: &Look, case: &CaseView) {
    let p = &look.palette;
    let badge = case.report.as_ref().map(|r| status_label(&r.status));
    let figures = case.results.key_figures();
    let title = figures.as_ref().map_or(tr("Figures"), |f| f.title);
    eng::panel_header(ui, look, title, |ui| {
        if let Some((text, tone)) = badge {
            pill(ui, p, text, tone);
        }
    });
    let Some(figures) = figures else {
        match case.results.trouble() {
            Some(message) => note(ui, p, message),
            None => {
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    ui.spinner();
                    ui.label(RichText::new(tr("Adding up the field…")).color(muted(p)));
                });
            }
        }
        return;
    };
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(&figures.value)
                .font(FontId::monospace(27.0))
                .color(for_egui::color(p.text_primary)),
        );
        ui.label(
            RichText::new(&figures.unit)
                .font(eng::body())
                .color(muted(p)),
        );
    });
    note(ui, p, &figures.line);
    ui.add_space(4.0);
    for (name, value) in &figures.rows {
        figure(ui, look, name, value);
    }
}

/// How the field is turned into colours.
fn contours(
    ui: &mut egui::Ui,
    look: &Look,
    viewer: &mut Viewer,
    fields: &[String],
    bench: &mut Bench,
) {
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Contours"), |_| {});
    let line = |ui: &mut egui::Ui, name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.add_space(4.0);
            ui.label(RichText::new(name).font(eng::body()).color(muted(p)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(4.0);
                add(ui);
            });
        });
    };
    let shown = viewer.field().unwrap_or_default().to_owned();
    let said = |f: &str| match fieldview::field_name(f) {
        Some(name) => format!("{name} ({f})"),
        None => f.to_owned(),
    };
    let mut pick = None;
    line(ui, tr("Field"), &mut |ui| {
        egui::ComboBox::from_id_salt("contours-field")
            .width((ui.available_width() - 8.0).min(180.0))
            .selected_text(said(&shown))
            .truncate()
            .show_ui(ui, |ui| {
                for f in fields {
                    if ui.selectable_label(*f == shown, said(f)).clicked() && *f != shown {
                        pick = Some(f.clone());
                    }
                }
            });
    });
    if let Some(field) = pick {
        viewer.set_field(&field);
    }
    line(ui, tr("Bands"), &mut |ui| {
        let mut levels = viewer.contours.levels;
        for (value, word) in [(20, "20"), (10, "10"), (0, tr("Smooth"))] {
            if ui
                .add(egui::Button::selectable(levels == value, word))
                .clicked()
            {
                levels = value;
            }
        }
        viewer.contours.levels = levels;
    });
    // The limits say what the scale goes from and to until the person types others.
    let range = viewer.scale_range();
    if bench.limits_of != range {
        bench.limits_of = range;
        bench.limits = range.map_or_else(Default::default, |(a, b)| [a, b].map(fieldview::label));
    }
    let mut typed = false;
    for (name, text) in [tr("From"), tr("To")].into_iter().zip(&mut bench.limits) {
        line(ui, name, &mut |ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(text)
                    .frame(eng::field(look))
                    .font(eng::value_font())
                    .align(egui::Align2::RIGHT_CENTER)
                    .desired_width(96.0),
            );
            typed |= edit.lost_focus();
        });
    }
    if typed {
        let numbers = bench
            .limits
            .each_ref()
            .map(|t| t.trim().replace(',', ".").parse::<f32>().ok());
        if let [Some(from), Some(to)] = numbers
            && from.is_finite()
            && to.is_finite()
            && to > from
        {
            if Some((from, to)) != range {
                viewer.contours.limits = Some((from, to));
            }
        } else {
            // Not a scale: the last one stays.
            bench.limits_of = None;
        }
    }
    if viewer.contours.limits.is_some() {
        line(ui, "", &mut |ui| {
            if ui.button(tr("Fit to the field")).clicked() {
                viewer.contours.limits = None;
            }
        });
    }
    if viewer.is_painted() {
        line(ui, "", &mut |ui| {
            if ui.button(tr("Back to the field")).clicked() {
                viewer.paint(None);
            }
        });
    }
}

// --- The island at the bottom ----------------------------------------------------------------

fn bottom_island(
    ui: &mut egui::Ui,
    look: &Look,
    case: &mut CaseView,
    source: &Source,
    times: bool,
    plots: bool,
) {
    let p = look.palette;
    if times && let Some(Ok(viewer)) = &mut case.viewer {
        ui.allocate_ui(vec2(ui.available_width(), TIMES - 6.0), |ui| {
            viewer.times_bar(ui, &p, source);
        });
        ui.add_space(4.0);
    }
    if !plots {
        return;
    }
    let room = ui.available_rect_before_wrap();
    let line = (Step::of(case.tab) == Step::Results)
        .then(|| case.results.axis())
        .flatten();
    let residuals = !case.residuals.is_empty() || Step::of(case.tab) == Step::Calculation;
    let both = line.is_some() && residuals;
    let (first, second) = if both {
        let half = (room.width() - 12.0) / 2.0;
        (
            Rect::from_min_size(room.min, vec2(half, room.height())),
            Rect::from_min_max(Pos2::new(room.right() - half, room.top()), room.max),
        )
    } else {
        (room, room)
    };
    if let Some(line) = line {
        let picture = chart::Chart {
            title: line.title.clone(),
            x_unit: "m".to_owned(),
            series: line
                .runs
                .iter()
                .map(|run| chart::Series::new("", 0, run.clone()))
                .collect(),
            ..chart::Chart::default()
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(first), |ui| {
            let id = Id::NULL.with("vortia-line-chart");
            chart::show(ui, look, &picture, &mut case.bench.line_view, id);
        });
    }
    if residuals {
        ui.scope_builder(egui::UiBuilder::new().max_rect(second), |ui| {
            residual_chart(ui, look, &case.residuals, &mut case.bench.residual_view);
        });
    }
}

/// How the residuals have fallen, one line per equation, on a logarithmic axis.
pub(super) fn residual_chart(
    ui: &mut egui::Ui,
    look: &Look,
    residuals: &Residuals,
    view: &mut chart::ChartView,
) {
    let mut picture = chart::Chart {
        title: tr("Residuals").to_owned(),
        empty: tr("The residuals appear as the solver reports each step.").to_owned(),
        y_log: true,
        ..chart::Chart::default()
    };
    if let Some(([t0, t1], [lo, hi])) = residuals.bounds() {
        // Whole decades: the axis runs from the one under the smallest residual to the one over
        // the largest, so a flat run still has a visible range.
        let top = hi.log10().ceil().max(lo.log10().floor() + 1.0);
        let bottom = lo.log10().floor();
        picture.x_range = Some((t0, if t1 > t0 { t1 } else { t0 + 1.0 }));
        picture.y_range = Some((10f64.powf(bottom), 10f64.powf(top)));
        picture.series = residuals
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| chart::Series::new(s.field.clone(), i, s.points.clone()))
            .collect();
    }
    chart::show(ui, look, &picture, view, Id::NULL.with("vortia-residuals"));
}

fn full_island_status(ui: &mut egui::Ui, look: &Look, room: Rect, case: &mut CaseView) {
    ui.painter().rect_filled(
        room,
        layout::ISLAND_RADIUS,
        for_egui::color(look.palette.surface_panel),
    );
    #[cfg(test)]
    super::shell::tests::note_island(ui.ctx(), room);
    let mut fit = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        shell::status_bar(ui, look, case, &mut |ui| {
            fit = eng::status_toggle(ui, look, "fit", tr("Fit the view"), false)
                .on_hover_text(tr("Fit the view"))
                .clicked();
        });
    });
    if fit && let Some(Ok(viewer)) = &mut case.viewer {
        viewer.refit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_islands_never_overlap_and_leave_room_for_the_picture() {
        for size in [vec2(1440.0, 860.0), vec2(1100.0, 610.0), vec2(860.0, 520.0)] {
            for side in [Side::Figures, Side::Form, Side::Rows] {
                for bottom in [0.0, 56.0, 232.0] {
                    let area = Rect::from_min_size(Pos2::new(0.0, 40.0), size);
                    let plan = plan(area, side, bottom);
                    let mut all = vec![plan.row, plan.left, plan.right, plan.status];
                    all.extend(plan.bottom);
                    for (i, a) in all.iter().enumerate() {
                        assert!(area.contains_rect(*a), "{size:?} {a:?}");
                        for b in all.iter().skip(i + 1) {
                            assert!(!a.intersects(*b), "{size:?}: {a:?} over {b:?}");
                        }
                    }
                    assert!(plan.clear.width() > 180.0, "{size:?} {:?}", plan.clear);
                    assert!(plan.clear.height() > 100.0, "{size:?} {:?}", plan.clear);
                }
            }
        }
    }

    #[test]
    fn every_view_belongs_to_one_step_that_opens_on_a_view_of_its_own() {
        for step in Step::ALL {
            assert_eq!(Step::of(step.first()), step);
        }
    }
}
