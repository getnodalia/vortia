//! The Results tab: a calculated case looked into. The field's range over the domain and on each
//! patch with what flows through it, a probe at a point, and a line plotted and saved as CSV.
//!
//! Everything is calculated by `vortia-post`, on a thread, so a large case does not freeze the
//! window; this file holds the forms, the jobs and the drawing.

use crate::fieldview;
use crate::i18n::{tr, trf};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::{Arc, mpsc};

use eframe::egui::{self, Align2, Context, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use nodalia_theme::{Palette, component, font_size, for_egui, space};
use vortia_core::{Aabb, Vec3};
use vortia_mesh::PatchKind;
use vortia_post::{
    AirfoilReport, Case, DuctReport, FieldReport, FieldValues, ForceReport, OpeningsReport,
    RotorReport, Sample, SectionReport, SurfaceReport, TubeBankReport, WallReport,
};

mod airfoil;
mod analysis;
mod compare;
mod duct;
mod forces;
mod form;
mod openings;
mod rotor;
mod summary;
mod surface;
mod tube_bank;

use super::{accent_button, corner, muted};
use analysis::{SectionForm, section_card};
use compare::{CompareForm, compare_card};
use forces::{ForcesForm, forces_card};
use surface::{SurfaceForm, surface_card};

/// The times offered: the last ones, which is where a run ends up.
const MAX_TIMES: usize = 200;
/// Points a line starts with.
const LINE_POINTS: usize = 100;
/// The height of the plot.
const PLOT_HEIGHT: f32 = 220.0;

/// An analysis of the results, in an island of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Card {
    Overview,
    Openings,
    Surface,
    Walls,
    Probe,
    Line,
    Section,
    Forces,
    Compare,
}

/// A calculation on a thread: not asked for, running, or done.
#[derive(Default)]
pub(super) enum Slot<T> {
    #[default]
    Idle,
    Working(mpsc::Receiver<Result<T, String>>),
    Done(Result<T, String>),
}

impl<T> Slot<T> {
    pub(super) fn poll(&mut self) {
        let arrived = match self {
            Slot::Working(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(tr("The calculation stopped unexpectedly.").to_owned()))
                }
            },
            _ => None,
        };
        if let Some(result) = arrived {
            *self = Slot::Done(result);
        }
    }

    pub(super) fn is_idle(&self) -> bool {
        matches!(self, Slot::Idle)
    }

    pub(super) fn is_working(&self) -> bool {
        matches!(self, Slot::Working(_))
    }

    /// What the calculation gave, once; the slot is free again afterwards.
    pub(super) fn take(&mut self) -> Option<Result<T, String>> {
        self.poll();
        if !matches!(self, Slot::Done(_)) {
            return None;
        }
        match std::mem::take(self) {
            Slot::Done(result) => Some(result),
            _ => None,
        }
    }
}

pub(super) fn spawn<T: Send + 'static>(
    ctx: &Context,
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Slot<T> {
    let (tx, rx) = mpsc::channel();
    let repaint = ctx.clone();
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(AssertUnwindSafe(job))
            .unwrap_or_else(|_| Err(tr("The calculation stopped unexpectedly.").to_owned()));
        let _ = tx.send(result);
        repaint.request_repaint();
    });
    Slot::Working(rx)
}

/// Three numbers as typed.
#[derive(Clone, Default)]
struct PointForm([String; 3]);

impl PointForm {
    fn of(p: Vec3) -> Self {
        Self([p.x, p.y, p.z].map(plain))
    }

    fn parse(&self, what: &str) -> Result<Vec3, String> {
        let mut n = self
            .0
            .iter()
            .map(|t| t.trim().parse::<f64>().ok().filter(|v| v.is_finite()));
        match (n.next().flatten(), n.next().flatten(), n.next().flatten()) {
            (Some(x), Some(y), Some(z)) => Ok(Vec3::new(x, y, z)),
            _ => Err(trf("The {} needs three numbers.", &[&what])),
        }
    }
}

/// A line as typed: where it starts, where it ends and how many points it takes.
#[derive(Clone, Default)]
struct LineForm {
    start: PointForm,
    end: PointForm,
    points: String,
}

impl LineForm {
    /// Along the longest side of the mesh, through its middle.
    fn along(bounds: &Aabb) -> Self {
        let (centre, size) = (bounds.center(), bounds.size());
        let axis = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        let (mut start, mut end) = (centre, centre);
        start[axis] = bounds.min[axis];
        end[axis] = bounds.max[axis];
        Self {
            start: PointForm::of(start),
            end: PointForm::of(end),
            points: LINE_POINTS.to_string(),
        }
    }

    fn parse(&self) -> Result<(Vec3, Vec3, usize), String> {
        let start = self.start.parse(tr("line's start"))?;
        let end = self.end.parse(tr("line's end"))?;
        let points = self
            .points
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=vortia_post::MAX_LINE_POINTS).contains(n))
            .ok_or_else(|| {
                trf(
                    "The number of points is between 1 and {}.",
                    &[&vortia_post::MAX_LINE_POINTS],
                )
            })?;
        Ok((start, end, points))
    }
}

/// A line sampled.
struct Profile {
    time: String,
    field: String,
    values: FieldValues,
    samples: Vec<Sample>,
    /// The table of the means around the axis of the rotor, when that is what was sampled.
    means: Option<String>,
}

impl Profile {
    /// The mean around the axis of the rotor of each point of the line: a vector has then a part
    /// away from the axis, one around it and one along it.
    fn around(
        case: &Case,
        time: &str,
        field: &str,
        line: (Vec3, Vec3),
        points: usize,
    ) -> Result<Self, String> {
        let around = case
            .around_axis(time, field, line.0, line.1, points)
            .map_err(|e| e.to_string())?;
        let table = around.csv(field);
        let samples = around.rings.into_iter().map(|r| Sample {
            distance: r.distance,
            point: r.point,
            cell: None,
            value: r.value,
        });
        Ok(Self {
            time: time.to_owned(),
            field: field.to_owned(),
            values: if around.vector {
                FieldValues::Vector(Vec::new())
            } else {
                FieldValues::Scalar(Vec::new())
            },
            samples: samples.collect(),
            means: Some(table),
        })
    }

    fn take(
        case: &Case,
        time: &str,
        field: &str,
        line: (Vec3, Vec3),
        points: usize,
    ) -> Result<Self, String> {
        let (values, samples) = case
            .sample_line(time, field, line.0, line.1, points)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            time: time.to_owned(),
            field: field.to_owned(),
            values,
            samples,
            means: None,
        })
    }

    /// What can be plotted: a scalar, or each component of a vector and its length.
    fn choices(&self) -> Vec<String> {
        match self.values {
            FieldValues::Scalar(_) => vec![self.field.clone()],
            FieldValues::Vector(_) => {
                let [a, b, c] = if self.means.is_some() {
                    [tr("outwards"), tr("with the turn"), tr("along the axis")]
                } else {
                    ["x", "y", "z"]
                };
                [a, b, c, tr("magnitude")].map(str::to_owned).to_vec()
            }
        }
    }

    /// `(distance, value)` of every point inside the mesh, in runs: a point outside breaks the line.
    fn runs(&self, choice: usize) -> Vec<Vec<(f64, f64)>> {
        let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut open = false;
        for s in &self.samples {
            let value = match s.value.as_slice() {
                [] => None,
                [v] => Some(*v),
                [x, y, z] => match choice {
                    0 => Some(*x),
                    1 => Some(*y),
                    2 => Some(*z),
                    _ => Some((x * x + y * y + z * z).sqrt()),
                },
                _ => None,
            };
            match value {
                Some(v) => {
                    if !open {
                        runs.push(Vec::new());
                        open = true;
                    }
                    if let Some(run) = runs.last_mut() {
                        run.push((s.distance, v));
                    }
                }
                None => open = false,
            }
        }
        runs
    }
}

/// A probe read.
struct Probe {
    at: Vec3,
    cell: Option<usize>,
    value: Vec<f64>,
}

impl Probe {
    fn read(case: &Case, time: &str, field: &str, at: Vec3) -> Result<Self, String> {
        let s = case.probe(time, field, at).map_err(|e| e.to_string())?;
        Ok(Self {
            at,
            cell: s.cell,
            value: s.value,
        })
    }
}

/// What the Results tab holds for one case.
#[derive(Default)]
pub struct Results {
    case: Slot<Arc<Case>>,
    times: Vec<String>,
    fields: Vec<String>,
    time: Option<String>,
    field: Option<String>,
    report: Slot<FieldReport>,
    walls: Slot<Vec<WallReport>>,
    /// The case read as a heated duct, when it is one.
    duct: Slot<Option<DuctReport>>,
    /// The case read as a bank of tubes, when it is one, and what is drawn around a tube.
    tube_bank: Slot<Option<TubeBankReport>>,
    rotors: Slot<Vec<RotorReport>>,
    airfoil: Slot<Option<AirfoilReport>>,
    along: airfoil::Along,
    openings: Slot<Option<OpeningsReport>>,
    around: tube_bank::Around,
    line: LineForm,
    /// Whether the line is swept around the axis of the rotor.
    sweep: bool,
    profile: Slot<Profile>,
    choice: usize,
    point: PointForm,
    probe: Slot<Probe>,
    section_form: SectionForm,
    section: Slot<SectionReport>,
    saved: Option<(bool, String)>,
    /// The run writes `rho`: a gas, whose forces need a reference density.
    compressible: bool,
    forces_form: ForcesForm,
    forces: Slot<ForceReport>,
    saved_forces: Option<(bool, String)>,
    surface_form: SurfaceForm,
    surface: Slot<SurfaceReport>,
    saved_surface: Option<(bool, String)>,
    /// A quantity of the surface the person asked to see painted on the body; the case screen
    /// takes it to the viewer.
    pub(super) paint: Option<crate::facepaint::FacePaint>,
    saved_report: Option<(bool, String)>,
    /// The field along the middle of the case, for the plot under the picture, and the last one
    /// that was read: it stays up while the next is on its way.
    axis: Slot<Option<AxisLine>>,
    axis_shown: Option<AxisLine>,
    /// A time that is drawn and was not among the ones read, once the case was read again for it.
    missing: Option<String>,
    /// The report was asked for from outside its card.
    save_report: bool,
    compare_form: CompareForm,
    /// The case was read and the forms filled in once.
    started: bool,
}

impl Results {
    /// Has the tab write the report the next time it is drawn.
    pub(super) fn ask_for_report(&mut self) {
        self.save_report = true;
    }

    /// Takes what the threads finished and starts what is wanted.
    pub(super) fn update(&mut self, dir: &Path, ctx: &Context) {
        self.case.poll();
        self.report.poll();
        self.walls.poll();
        self.duct.poll();
        self.tube_bank.poll();
        self.rotors.poll();
        self.airfoil.poll();
        self.openings.poll();
        self.axis.poll();
        if let Slot::Done(Ok(line)) = &self.axis {
            self.axis_shown.clone_from(line);
        }
        if self.forces_form.is_empty()
            && let Slot::Done(Ok(walls)) = &self.walls
        {
            self.forces_form.with_walls(walls, self.compressible);
        }
        self.profile.poll();
        self.probe.poll();
        self.section.poll();
        self.forces.poll();
        self.surface.poll();
        if self.case.is_idle() {
            let dir = dir.to_owned();
            self.case = spawn(ctx, move || {
                Case::open(&dir).map(Arc::new).map_err(|e| e.to_string())
            });
        }
        let Slot::Done(Ok(case)) = &self.case else {
            return;
        };
        let case = Arc::clone(case);
        if !self.started {
            self.started = true;
            let mut names: Vec<String> = case
                .times()
                .map(|t| t.into_iter().map(|t| t.name).collect())
                .unwrap_or_default();
            let skip = names.len().saturating_sub(MAX_TIMES);
            names.drain(..skip);
            self.times = names;
            let bounds = case.bounds();
            self.line = LineForm::along(&bounds);
            self.point = PointForm::of(bounds.center());
            let has_rho = self
                .times
                .last()
                .and_then(|t| case.field_names(t).ok())
                .is_some_and(|names| names.iter().any(|n| n == "rho"));
            self.section_form = SectionForm::across(&bounds, has_rho);
            self.compressible = has_rho;
            if let Some(last) = self.times.last().cloned() {
                self.set_time(&case, &last);
            }
        }
        if self.walls.is_idle()
            && let Some(time) = self.time.clone()
        {
            let case = Arc::clone(&case);
            self.walls = spawn(ctx, move || walls_of(&*placed(case, &time)?, &time));
        }
        if self.duct.is_idle()
            && let Some(time) = self.time.clone()
        {
            let case = Arc::clone(&case);
            self.duct = spawn(ctx, move || Ok(duct::of(&case, &time)));
        }
        if self.tube_bank.is_idle()
            && let Some(time) = self.time.clone()
        {
            let case = Arc::clone(&case);
            self.tube_bank = spawn(ctx, move || Ok(tube_bank::of(&case, &time)));
        }
        if self.rotors.is_idle()
            && let Some(time) = self.time.clone()
        {
            let case = Arc::clone(&case);
            self.rotors = spawn(ctx, move || Ok(rotor::of(&*placed(case, &time)?, &time)));
        }
        if self.airfoil.is_idle()
            && let Some(time) = self.time.clone()
        {
            let case = Arc::clone(&case);
            self.airfoil = spawn(ctx, move || Ok(airfoil::of(&case, &time)));
        }
        if self.openings.is_idle()
            && let Some(time) = self.time.clone()
        {
            let case = Arc::clone(&case);
            self.openings = spawn(ctx, move || Ok(openings::of(&case, &time)));
        }
        if self.axis.is_idle()
            && let (Some(time), Some(field)) = (self.time.clone(), self.field.clone())
        {
            let case = Arc::clone(&case);
            self.axis = spawn(ctx, move || Ok(AxisLine::of(&case, &time, &field)));
        }
        if self.report.is_idle()
            && let (Some(time), Some(field)) = (self.time.clone(), self.field.clone())
        {
            let case = Arc::clone(&case);
            self.report = spawn(ctx, move || {
                case.report(&time, &field).map_err(|e| e.to_string())
            });
        }
    }

    /// Measures on this field at this time from now on.
    pub(super) fn look_at(&mut self, time: &str, field: &str) {
        let Slot::Done(Ok(case)) = &self.case else {
            return;
        };
        if !self.started {
            return;
        }
        let case = Arc::clone(case);
        if self.time.as_deref() != Some(time) {
            if self.times.iter().any(|t| t == time) {
                self.missing = None;
                self.set_time(&case, time);
            } else if self.missing.as_deref() != Some(time) {
                // A run has written more since the case was read.
                self.refresh();
                self.missing = Some(time.to_owned());
                return;
            }
        }
        if self.field.as_deref() != Some(field) && self.fields.iter().any(|f| f == field) {
            self.field = Some(field.to_owned());
            self.forget();
        }
    }

    /// Why nothing can be measured, when it cannot.
    pub(super) fn trouble(&self) -> Option<&str> {
        match (&self.case, &self.report) {
            (Slot::Done(Err(message)), _) | (_, Slot::Done(Err(message))) => Some(message),
            _ => None,
        }
    }

    /// The field along the middle of the case.
    pub(super) fn axis(&self) -> Option<&AxisLine> {
        self.axis_shown.as_ref()
    }

    /// The point of the probe on the picture, with what was read there.
    pub(super) fn mark(&self) -> Option<crate::viewer::Mark> {
        let Slot::Done(Ok(probe)) = &self.probe else {
            return None;
        };
        probe.cell?;
        let value = match probe.value.as_slice() {
            [x, y, z] => (x * x + y * y + z * z).sqrt(),
            [one] => *one,
            _ => return None,
        };
        let field = self.field.as_deref().unwrap_or_default();
        Some(crate::viewer::Mark {
            at: [probe.at.x, probe.at.y, probe.at.z].map(|v| v as f32),
            text: format!("{} {}", said(value), fieldview::unit_of(field)),
        })
    }

    /// The figures this flow is judged by: the coefficients of an airfoil, what goes through the
    /// openings, or how the field is spread when it has neither.
    pub(super) fn key_figures(&self) -> Option<KeyFigures> {
        let four = said;
        let row = |name: &str, value: String| (name.to_owned(), value);
        if let Slot::Done(Ok(Some(foil))) = &self.airfoil {
            let mut rows = vec![
                row(tr("Drag"), format!("{:.5}", foil.cd)),
                row(tr("Moment"), format!("{:.4}", foil.cm)),
            ];
            if foil.cd > 0.0 {
                rows.push(row(
                    tr("Lift over drag"),
                    format!("{:.1}", foil.cl / foil.cd),
                ));
            }
            return Some(KeyFigures {
                title: tr("Airfoil"),
                value: format!("{:.4}", foil.cl),
                unit: tr("lift coefficient").to_owned(),
                line: trf(
                    "{} at {}°",
                    &[&foil.settings.profile, &plain(foil.settings.alpha)],
                ),
                rows,
            });
        }
        if matches!(self.openings, Slot::Working(_))
            || matches!(self.airfoil, Slot::Working(_))
            || matches!(self.rotors, Slot::Working(_))
        {
            return None;
        }
        if let Slot::Done(Ok(rotors)) = &self.rotors
            && let [rotor] = rotors.as_slice()
        {
            return Some(rotor::figures(rotor));
        }
        if let Slot::Done(Ok(Some(r))) = &self.openings {
            return Some(through(r));
        }
        let Slot::Done(Ok(report)) = &self.report else {
            return None;
        };
        let v = &report.volume;
        Some(KeyFigures {
            title: tr("Figures"),
            value: match v.average.as_slice() {
                [one] => four(*one),
                many => four(many.iter().map(|v| v * v).sum::<f64>().sqrt()),
            },
            unit: fieldview::unit_of(&report.field).to_owned(),
            line: trf("Average of {}", &[&report.field]),
            rows: vec![
                row(tr("Minimum"), shown(&v.min)),
                row(tr("Maximum"), shown(&v.max)),
                row(tr("Volume"), format!("{} m³", plain(v.volume))),
            ],
        })
    }

    fn set_time(&mut self, case: &Case, time: &str) {
        self.time = Some(time.to_owned());
        self.fields = case.field_names(time).unwrap_or_default();
        let keep = self
            .field
            .as_ref()
            .filter(|f| self.fields.contains(f))
            .cloned();
        let default = ["p", "T", "U"]
            .iter()
            .find(|f| self.fields.iter().any(|n| n == *f))
            .map(|f| (*f).to_owned())
            .or_else(|| self.fields.first().cloned());
        self.field = keep.or(default);
        self.forget();
    }

    /// What was calculated for another time or field is not what is asked for any more.
    fn forget(&mut self) {
        self.report = Slot::Idle;
        self.walls = Slot::Idle;
        self.duct = Slot::Idle;
        self.tube_bank = Slot::Idle;
        self.rotors = Slot::Idle;
        self.airfoil = Slot::Idle;
        self.openings = Slot::Idle;
        self.profile = Slot::Idle;
        self.probe = Slot::Idle;
        self.axis = Slot::Idle;
        self.section = Slot::Idle;
        self.saved = None;
        self.forces = Slot::Idle;
        self.saved_forces = None;
        self.surface = Slot::Idle;
        self.saved_surface = None;
        self.saved_report = None;
    }

    /// Reads the case again, for a run that wrote more times.
    pub(super) fn refresh(&mut self) {
        let (time, field) = (self.time.take(), self.field.take());
        *self = Self {
            axis_shown: self.axis_shown.take(),
            ..Self::default()
        };
        self.time = time;
        self.field = field;
    }
}

/// Four digits, and a power of ten where plain figures would be mostly zeros.
fn said(v: f64) -> String {
    if v == 0.0 || (1.0e-3..1.0e6).contains(&v.abs()) {
        duct::four_digits(v)
    } else {
        format!("{v:.3e}")
    }
}

/// The figures a flow is judged by: the one that matters most, and the rest under it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct KeyFigures {
    pub title: &'static str,
    pub value: String,
    pub unit: String,
    pub line: String,
    pub rows: Vec<(String, String)>,
}

/// What goes through a flow with openings.
fn through(r: &OpeningsReport) -> KeyFigures {
    let four = said;
    let (flow, pressure) = if r.kinematic {
        ("m³/s", "m²/s²")
    } else {
        ("kg/s", "Pa")
    };
    let into: f64 = r.openings.iter().map(|o| -o.flux.min(0.0)).sum();
    // The mean over the openings on one side, by what goes through each.
    let mean = |out: bool, of: &dyn Fn(&vortia_post::OpeningFlow) -> f64| {
        let side = || r.openings.iter().filter(move |o| (o.flux > 0.0) == out);
        let whole: f64 = side().map(|o| o.flux.abs()).sum();
        (whole > 0.0).then(|| side().map(|o| o.flux.abs() * of(o)).sum::<f64>() / whole)
    };
    let mut rows = Vec::new();
    if let Some(speed) = mean(true, &|o| o.speed) {
        rows.push((tr("Speed out").to_owned(), format!("{} m/s", four(speed))));
    }
    if let (Some(from), Some(to)) = (mean(false, &|o| o.pressure), mean(true, &|o| o.pressure)) {
        rows.push((
            tr("Pressure drop").to_owned(),
            format!("{} {pressure}", four(from - to)),
        ));
    }
    if let Some(out) = r.mean_outflow() {
        rows.push((tr("Temperature out").to_owned(), format!("{out:.1} K")));
    }
    rows.push((
        tr("Mass imbalance").to_owned(),
        format!("{:.3} %", r.imbalance.abs()),
    ));
    KeyFigures {
        title: tr("Flow"),
        value: four(into),
        unit: flow.to_owned(),
        line: trf("Through {} openings, at {}", &[&r.openings.len(), &r.time]),
        rows,
    }
}

/// The field along the middle of the case, from one end of its longest side to the other.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AxisLine {
    pub title: String,
    pub runs: Vec<Vec<(f64, f64)>>,
}

impl AxisLine {
    fn of(case: &Case, time: &str, field: &str) -> Option<Self> {
        let bounds = case.bounds();
        let size = bounds.size();
        let (start, end, points) = LineForm::along(&bounds).parse().ok()?;
        let (axis, across) = if size.x >= size.y && size.x >= size.z {
            ("x", Vec3::new(0.0, 0.48 * size.y, 0.0))
        } else if size.y >= size.z {
            ("y", Vec3::new(0.48 * size.x, 0.0, 0.0))
        } else {
            ("z", Vec3::new(0.48 * size.x, 0.0, 0.0))
        };
        // Through the middle; what is half of something, or a slice of something round, has its
        // axis along one side.
        let half = case.mesh().patches().iter().any(|p| {
            matches!(
                p.kind,
                PatchKind::Wedge | PatchKind::Symmetry | PatchKind::SymmetryPlane
            )
        });
        let (middle, side) = (Vec3::default(), across * -1.0);
        let lines = if half { [side, middle] } else { [middle, side] };
        let best = lines
            .into_iter()
            .filter_map(|shift| {
                let line = (start + shift, end + shift);
                let profile = Profile::take(case, time, field, line, points).ok()?;
                let inside = profile.samples.iter().filter(|s| s.cell.is_some()).count();
                Some((inside, profile))
            })
            .reduce(|a, b| if b.0 > a.0 { b } else { a })?;
        let (_, profile) = best;
        let runs = profile.runs(profile.choices().len().saturating_sub(1));
        let name = fieldview::field_name(field).unwrap_or(field);
        (!runs.is_empty()).then(|| Self {
            title: match fieldview::unit_of(field) {
                "" => trf("{} along {}", &[&name, &axis]),
                unit => format!("{} ({unit})", trf("{} along {}", &[&name, &axis])),
            },
            runs,
        })
    }
}

/// One analysis of the results.
pub(super) fn analysis(
    ui: &mut egui::Ui,
    p: &Palette,
    dir: &Path,
    results: &mut Results,
    which: Card,
) {
    results.update(dir, ui.ctx());
    let case = match &results.case {
        Slot::Working(_) | Slot::Idle => {
            wait(ui, tr("Reading the case…"));
            return;
        }
        Slot::Done(Err(message)) => {
            ui.colored_label(for_egui::color(p.status_danger_fg), message.as_str());
            return;
        }
        Slot::Done(Ok(case)) => Arc::clone(case),
    };
    if results.times.is_empty() {
        ui.label(RichText::new(tr("The case has no results yet. Run it first.")).color(muted(p)));
        if ui.button(tr("Look again")).clicked() {
            results.refresh();
        }
        return;
    }
    let nothing = |ui: &mut egui::Ui, text: &str| {
        ui.label(RichText::new(text).color(muted(p)));
    };
    match which {
        Card::Overview => {
            overview(ui, p, results);
            ui.add_space(space::SM);
            report_row(ui, p, &case, results);
            ui.add_space(space::MD);
            duct::duct_card(ui, p, &results.duct);
            tube_bank::tube_bank_card(ui, p, &results.tube_bank, &mut results.around);
            rotor::rotor_card(ui, p, &results.rotors);
            airfoil::airfoil_card(ui, p, &results.airfoil, &mut results.along);
        }
        Card::Openings => match &results.openings {
            Slot::Done(Ok(Some(_))) => openings::openings_card(ui, p, &results.openings),
            Slot::Done(_) => nothing(ui, tr("This flow has no openings to compare.")),
            _ => wait(ui, tr("Adding up the field…")),
        },
        Card::Walls => match &results.walls {
            Slot::Done(Ok(walls)) if walls.is_empty() => {
                nothing(ui, tr("The case has no walls."));
            }
            Slot::Done(_) => walls_card(ui, p, &results.walls),
            _ => wait(ui, tr("Adding up the field…")),
        },
        Card::Probe => probe_card(ui, p, &case, results),
        Card::Line => line_card(ui, p, &case, results),
        Card::Section => section_card(ui, p, &case, results),
        Card::Forces => forces_card(ui, p, &case, results),
        Card::Surface => surface_card(ui, p, &case, results),
        Card::Compare => compare_card(ui, p, dir, results),
    }
}

/// The button that writes what the tab shows as a Markdown report in the case.
fn report_row(ui: &mut egui::Ui, p: &Palette, case: &Arc<Case>, results: &mut Results) {
    let Slot::Done(Ok(report)) = &results.report else {
        return;
    };
    let asked = std::mem::take(&mut results.save_report);
    ui.horizontal(|ui| {
        if ui.button(tr("Save report")).clicked() || asked {
            let walls = match &results.walls {
                Slot::Done(Ok(walls)) => walls.as_slice(),
                _ => &[],
            };
            let forces = match &results.forces {
                Slot::Done(Ok(forces)) => Some(forces),
                _ => None,
            };
            let name = case
                .path()
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut body = summary::markdown(&name, report, walls, forces);
            if let Slot::Done(Ok(Some(duct))) = &results.duct {
                body.push_str(&duct::markdown(duct));
            }
            if let Slot::Done(Ok(Some(bank))) = &results.tube_bank {
                body.push_str(&tube_bank::markdown(bank));
            }
            if let Slot::Done(Ok(rotors)) = &results.rotors {
                body.push_str(&rotor::markdown(rotors));
            }
            if let Slot::Done(Ok(Some(foil))) = &results.airfoil {
                body.push_str(&airfoil::markdown(foil));
            }
            if let Slot::Done(Ok(Some(openings))) = &results.openings {
                body.push_str(&openings::markdown(openings));
            }
            let field: String = report
                .field
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let file = format!("report-{field}.md");
            results.saved_report = Some(analysis::write_report(
                case.path(),
                "report",
                &report.time,
                &file,
                &body,
            ));
        }
        if let Some((ok, message)) = &results.saved_report {
            let tone = if *ok {
                p.status_success_fg
            } else {
                p.status_danger_fg
            };
            ui.colored_label(for_egui::color(tone), message.as_str());
        }
    });
}

/// What the flow does to each wall patch; the reason when there is nothing to show.
fn walls_of(case: &Case, time: &str) -> Result<Vec<WallReport>, String> {
    let names: Vec<String> = case
        .mesh()
        .patches()
        .iter()
        .filter(|p| p.kind == PatchKind::Wall && p.size > 0)
        .map(|p| p.name.clone())
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    names
        .iter()
        .map(|name| case.wall(time, name).map_err(|e| e.to_string()))
        .collect()
}

fn wait(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(text);
    });
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        add(ui)
    })
    .inner
}

/// A number with a few digits, plain where it is of a size to read and scientific otherwise.
fn plain(v: f64) -> String {
    if v == 0.0 {
        return "0".to_owned();
    }
    if !v.is_finite() {
        return format!("{v}");
    }
    if (1.0e-3..1.0e6).contains(&v.abs()) {
        let s = format!("{v:.5}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        // The digits that are there: `8e-4`, not `8.0000e-4`.
        let s = format!("{v:.4e}");
        match s.split_once('e') {
            Some((digits, power)) => {
                format!(
                    "{}e{power}",
                    digits.trim_end_matches('0').trim_end_matches('.')
                )
            }
            None => s,
        }
    }
}

fn shown(values: &[f64]) -> String {
    match values {
        [one] => plain(*one),
        many => format!(
            "({})",
            many.iter().map(|v| plain(*v)).collect::<Vec<_>>().join(" ")
        ),
    }
}

fn overview(ui: &mut egui::Ui, p: &Palette, results: &Results) {
    card(ui, |ui| match &results.report {
        Slot::Idle | Slot::Working(_) => wait(ui, tr("Adding up the field…")),
        Slot::Done(Err(message)) => {
            ui.colored_label(for_egui::color(p.status_danger_fg), message.as_str());
        }
        Slot::Done(Ok(report)) => {
            ui.label(RichText::new(trf("{} at {}", &[&report.field, &report.time])).strong());
            ui.add_space(space::SM);
            let v = &report.volume;
            let look = super::shell::look_of(ui.ctx());
            ui.scope(|ui| {
                for (name, value) in [
                    (tr("Cells"), v.cells.to_string()),
                    (tr("Volume"), plain(v.volume)),
                    (tr("Average"), shown(&v.average)),
                    (tr("Minimum"), shown(&v.min)),
                    (tr("Maximum"), shown(&v.max)),
                    (tr("Integral"), shown(&v.integral)),
                ] {
                    super::workspace::figure(ui, &look, name, &value);
                }
            });
            ui.add_space(space::MD);
            ui.label(RichText::new(tr("Patches")).color(muted(p)));
            egui::ScrollArea::horizontal()
                .id_salt("results-patches-scroll")
                .show(ui, |ui| {
                    egui::Grid::new("results-patches")
                        .num_columns(7)
                        .spacing([space::LG, space::XS])
                        .striped(true)
                        .show(ui, |ui| {
                            for head in [
                                tr("Patch"),
                                tr("Type"),
                                tr("Area"),
                                tr("Average"),
                                tr("Minimum"),
                                tr("Maximum"),
                                tr("Flux out"),
                            ] {
                                ui.label(
                                    RichText::new(head).size(font_size::SMALL).color(muted(p)),
                                );
                            }
                            ui.end_row();
                            for patch in &report.patches {
                                let s = &patch.stats;
                                ui.label(&patch.name);
                                ui.label(RichText::new(&patch.kind).color(muted(p)));
                                ui.label(plain(s.area));
                                ui.label(shown(&s.average));
                                ui.label(shown(&s.min));
                                ui.label(shown(&s.max));
                                ui.label(patch.flux.map_or_else(|| "–".to_owned(), plain));
                                ui.end_row();
                            }
                        });
                });
            let fluxes: Vec<f64> = report.patches.iter().filter_map(|p| p.flux).collect();
            if !fluxes.is_empty() {
                let total: f64 = fluxes.iter().sum();
                ui.add_space(space::SM);
                ui.label(
                    RichText::new(trf(
                        "Flux out of all patches: {} (zero when what comes in goes out)",
                        &[&plain(total)],
                    ))
                    .size(font_size::SMALL)
                    .color(muted(p)),
                );
            }
        }
    });
}

fn vector(v: vortia_core::Vec3) -> String {
    shown(&[v.x, v.y, v.z])
}

fn walls_card(ui: &mut egui::Ui, p: &Palette, walls: &Slot<Vec<WallReport>>) {
    let reports = match walls {
        Slot::Idle | Slot::Working(_) => return,
        Slot::Done(Ok(reports)) if reports.is_empty() => return,
        Slot::Done(Err(message)) => {
            card(ui, |ui| {
                ui.label(RichText::new(trf("Not worked out: {}", &[&message])).color(muted(p)));
            });
            return;
        }
        Slot::Done(Ok(reports)) => reports,
    };
    card(ui, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("results-walls-scroll")
            .show(ui, |ui| {
                egui::Grid::new("results-walls")
                    .num_columns(6)
                    .spacing([space::LG, space::XS])
                    .striped(true)
                    .show(ui, |ui| {
                        for head in [
                            tr("Patch"),
                            tr("Mean shear"),
                            tr("Viscous"),
                            tr("Pressure"),
                            tr("y+ (min, mean, max)"),
                            tr("Heat in"),
                        ] {
                            ui.label(RichText::new(head).size(font_size::SMALL).color(muted(p)));
                        }
                        ui.end_row();
                        for w in reports {
                            ui.label(&w.patch);
                            ui.label(vector(w.mean_shear()));
                            ui.label(vector(w.viscous_force));
                            ui.label(w.pressure_force.map_or_else(|| "–".to_owned(), vector));
                            ui.label(w.y_plus_range().map_or_else(
                                || "–".to_owned(),
                                |(lo, mean, hi)| {
                                    format!("{} / {} / {}", plain(lo), plain(mean), plain(hi))
                                },
                            ));
                            ui.label(w.heat_rate().map_or_else(
                                || "–".to_owned(),
                                |q| {
                                    let unit = if w.kinematic { "K m³/s" } else { "W" };
                                    format!("{} {unit}", plain(q))
                                },
                            ));
                            ui.end_row();
                        }
                    });
            });
        let units = if reports.iter().any(|w| w.kinematic) {
            tr("Per unit density (m²/s², m³/s²): the solver is incompressible.")
        } else {
            tr(tr(
                "Stress in Pa, force in N. Shear is the wall's pull on the fluid, so it is negative along the flow.",
            ))
        };
        ui.add_space(space::SM);
        ui.label(RichText::new(units).size(font_size::SMALL).color(muted(p)));
    });
}

/// The case with its mesh where it is at `time`, to measure on it.
fn placed(case: Arc<Case>, time: &str) -> Result<Arc<Case>, String> {
    case.at_time(time).map_err(|e| e.to_string())
}

fn probe_card(ui: &mut egui::Ui, p: &Palette, case: &Arc<Case>, results: &mut Results) {
    let mut ask = false;
    card(ui, |ui| {
        form::point(ui, p, tr("At"), &mut results.point.0);
        ui.add_space(space::SM);
        ask = accent_button(ui, p, tr("Read")).clicked();
        ui.add_space(space::SM);
        match &results.probe {
            Slot::Working(_) => wait(ui, tr("Reading…")),
            Slot::Done(Err(message)) => {
                ui.colored_label(for_egui::color(p.status_danger_fg), message.as_str());
            }
            Slot::Done(Ok(probe)) => {
                let text = match probe.cell {
                    Some(cell) => trf("{} in cell {}", &[&shown(&probe.value), &cell]),
                    None => trf(
                        "({} {} {}) is outside the mesh",
                        &[&plain(probe.at.x), &plain(probe.at.y), &plain(probe.at.z)],
                    ),
                };
                ui.label(text);
            }
            Slot::Idle => {}
        }
    });
    if ask {
        let (Some(time), Some(field)) = (results.time.clone(), results.field.clone()) else {
            return;
        };
        results.probe = match results.point.parse(tr("point")) {
            Err(message) => Slot::Done(Err(message)),
            Ok(at) => {
                let case = Arc::clone(case);
                spawn(ui.ctx(), move || {
                    Probe::read(&*placed(case, &time)?, &time, &field, at)
                })
            }
        };
    }
}

fn line_card(ui: &mut egui::Ui, p: &Palette, case: &Arc<Case>, results: &mut Results) {
    let (mut ask, mut save) = (false, false);
    let turns = matches!(&results.rotors, Slot::Done(Ok(rotors)) if !rotors.is_empty());
    card(ui, |ui| {
        form::point(ui, p, tr("From"), &mut results.line.start.0);
        form::point(ui, p, tr("To"), &mut results.line.end.0);
        form::amount(ui, p, tr("Points"), "", &mut results.line.points);
        // What a probe beside the blades measures, which only a case with a rotor has.
        if turns {
            ui.add_space(space::SM);
            ui.checkbox(&mut results.sweep, tr("Mean around the axis"));
            ui.label(
                RichText::new(tr(
                    "What a probe that stands still reads on average as the blades go by.",
                ))
                .size(font_size::SMALL)
                .color(muted(p)),
            );
        }
        ui.add_space(space::SM);
        ask = accent_button(ui, p, tr("Sample")).clicked();
        ui.add_space(space::SM);
        match &results.profile {
            Slot::Idle => {}
            Slot::Working(_) => wait(ui, tr("Sampling…")),
            Slot::Done(Err(message)) => {
                ui.colored_label(for_egui::color(p.status_danger_fg), message.as_str());
            }
            Slot::Done(Ok(profile)) => {
                ui.add_space(space::SM);
                let choices = profile.choices();
                if choices.len() > 1 {
                    ui.horizontal_wrapped(|ui| {
                        for (i, name) in choices.iter().enumerate() {
                            ui.selectable_value(&mut results.choice, i, name);
                        }
                    });
                }
                let choice = results.choice.min(choices.len().saturating_sub(1));
                plot(ui, p, &profile.runs(choice), &|x| {
                    trf("distance {}", &[&plain(x)])
                });
                ui.horizontal(|ui| {
                    save = ui.button(tr("Save CSV")).clicked();
                    if let Some((ok, message)) = &results.saved {
                        let tone = if *ok {
                            p.status_success_fg
                        } else {
                            p.status_danger_fg
                        };
                        ui.colored_label(for_egui::color(tone), message.as_str());
                    }
                });
            }
        }
    });
    if ask {
        let (Some(time), Some(field)) = (results.time.clone(), results.field.clone()) else {
            return;
        };
        results.saved = None;
        results.profile = match results.line.parse() {
            Err(message) => Slot::Done(Err(message)),
            Ok((start, end, points)) => {
                let case = Arc::clone(case);
                let read = if turns && results.sweep {
                    Profile::around
                } else {
                    Profile::take
                };
                spawn(ui.ctx(), move || {
                    read(&*placed(case, &time)?, &time, &field, (start, end), points)
                })
            }
        };
    }
    if save && let Slot::Done(Ok(profile)) = &results.profile {
        results.saved = Some(save_csv(case.path(), profile));
    }
}

/// Writes the line to `postProcessing/line/<time>/<field>.csv` in the case, where OpenFOAM keeps
/// what its sampling writes, or the means around the axis to `postProcessing/around`.
fn save_csv(dir: &Path, profile: &Profile) -> (bool, String) {
    let relative = Path::new("postProcessing")
        .join(if profile.means.is_some() {
            "around"
        } else {
            "line"
        })
        .join(&profile.time)
        .join(format!("{}.csv", profile.field));
    let text = match &profile.means {
        Some(table) => table.clone(),
        None => vortia_post::line_csv(&profile.field, &profile.values, &profile.samples),
    };
    match vortia_foamfile::write::atomic(&dir.join(&relative), text.as_bytes()) {
        Ok(()) => (true, trf("Saved to {}.", &[&relative.display()])),
        Err(e) => (false, e.to_string()),
    }
}

/// The values against where they are, said by `along`, with the range at the corners and the
/// reading under the pointer.
fn plot(ui: &mut egui::Ui, p: &Palette, runs: &[Vec<(f64, f64)>], along: &dyn Fn(f64) -> String) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), PLOT_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        corner(component::CONTROL_RADIUS),
        for_egui::color(p.surface_panel),
    );
    let points = || runs.iter().flatten().copied();
    let (Some(x0), Some(x1)) = (
        points().map(|(x, _)| x).reduce(f64::min),
        points().map(|(x, _)| x).reduce(f64::max),
    ) else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            tr("The line is outside the mesh"),
            FontId::proportional(font_size::SMALL),
            muted(p),
        );
        return;
    };
    let (mut y0, mut y1) = (
        points().map(|(_, y)| y).fold(f64::INFINITY, f64::min),
        points().map(|(_, y)| y).fold(f64::NEG_INFINITY, f64::max),
    );
    if y1 - y0 <= f64::EPSILON * y0.abs().max(1.0) {
        y0 -= 1.0;
        y1 += 1.0;
    }
    let (low, high) = (y0, y1);
    let pad = (high - low) * 0.06;
    let (y0, y1) = (low - pad, high + pad);
    let inner = rect.shrink2(Vec2::new(10.0, 22.0));
    let span_x = (x1 - x0).max(f64::EPSILON);
    let to_screen = |(x, y): (f64, f64)| {
        Pos2::new(
            inner.left() + ((x - x0) / span_x) as f32 * inner.width(),
            inner.bottom() - ((y - y0) / (y1 - y0)) as f32 * inner.height(),
        )
    };
    let grid = Stroke::new(1.0, for_egui::color(p.border_subtle));
    for y in [low, (low + high) / 2.0, high] {
        let at = to_screen((x0, y)).y;
        painter.line_segment(
            [Pos2::new(inner.left(), at), Pos2::new(inner.right(), at)],
            grid,
        );
    }
    let small = FontId::proportional(font_size::SMALL);
    painter.text(
        Pos2::new(rect.left() + 8.0, rect.top() + 4.0),
        Align2::LEFT_TOP,
        plain(high),
        small.clone(),
        muted(p),
    );
    painter.text(
        Pos2::new(rect.left() + 8.0, inner.bottom() - 2.0),
        Align2::LEFT_BOTTOM,
        plain(low),
        small.clone(),
        muted(p),
    );
    painter.text(
        Pos2::new(inner.left(), rect.bottom() - 4.0),
        Align2::LEFT_BOTTOM,
        plain(x0),
        small.clone(),
        muted(p),
    );
    painter.text(
        Pos2::new(inner.right(), rect.bottom() - 4.0),
        Align2::RIGHT_BOTTOM,
        along(x1),
        small.clone(),
        muted(p),
    );
    let ink = for_egui::color(p.accent_default);
    for run in runs {
        let line: Vec<Pos2> = run.iter().copied().map(to_screen).collect();
        if let [only] = line.as_slice() {
            painter.circle_filled(*only, 2.5, ink);
        } else {
            painter.add(egui::Shape::line(line, Stroke::new(2.0, ink)));
        }
    }
    if let Some(at) = response
        .hover_pos()
        .filter(|at| inner.expand2(Vec2::new(6.0, 0.0)).contains(*at))
        && let Some((x, y)) = points().min_by(|a, b| {
            let (da, db) = (
                (to_screen(*a).x - at.x).abs(),
                (to_screen(*b).x - at.x).abs(),
            );
            da.total_cmp(&db)
        })
    {
        let spot = to_screen((x, y));
        painter.circle_filled(spot, 4.0, ink);
        let text = trf("{} at {}", &[&plain(y), &plain(x)]);
        let anchor = if spot.x > rect.center().x {
            Align2::RIGHT_BOTTOM
        } else {
            Align2::LEFT_BOTTOM
        };
        painter.text(
            Pos2::new(spot.x, (spot.y - 8.0).max(rect.top() + 16.0)),
            anchor,
            text,
            FontId::proportional(font_size::SMALL),
            for_egui::color(p.text_primary),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(distance: f64, value: &[f64]) -> Sample {
        Sample {
            distance,
            point: Vec3::default(),
            cell: (!value.is_empty()).then_some(0),
            value: value.to_vec(),
        }
    }

    #[test]
    fn a_line_goes_along_the_longest_side_through_the_middle() {
        let bounds = Aabb {
            min: Vec3::new(0.0, 0.0, 0.0),
            max: Vec3::new(2.0, 8.0, 4.0),
        };
        let form = LineForm::along(&bounds);
        let (start, end, points) = form.parse().unwrap();
        assert_eq!(
            (start, end),
            (Vec3::new(1.0, 0.0, 2.0), Vec3::new(1.0, 8.0, 2.0))
        );
        assert_eq!(points, LINE_POINTS);
    }

    #[test]
    fn what_cannot_be_a_line_is_said() {
        let mut form = LineForm::along(&Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        });
        form.points = "0".into();
        assert!(form.parse().unwrap_err().contains("between 1 and"));
        form.points = "10".into();
        form.end.0[1] = "nan".into();
        assert!(form.parse().unwrap_err().contains("line's end"));
        form.end.0[1] = "1".into();
        form.start.0[0] = "1e999".into();
        assert!(form.parse().unwrap_err().contains("line's start"));
    }

    #[test]
    fn a_point_outside_the_mesh_breaks_the_line() {
        let profile = Profile {
            time: "1".into(),
            field: "T".into(),
            values: FieldValues::Scalar(vec![]),
            samples: vec![
                sample(0.0, &[1.0]),
                sample(1.0, &[2.0]),
                sample(2.0, &[]),
                sample(3.0, &[4.0]),
            ],
            means: None,
        };
        assert_eq!(
            profile.runs(0),
            vec![vec![(0.0, 1.0), (1.0, 2.0)], vec![(3.0, 4.0)]]
        );
    }

    #[test]
    fn a_vector_plots_by_component_or_length() {
        let profile = Profile {
            time: "1".into(),
            field: "U".into(),
            values: FieldValues::Vector(vec![]),
            samples: vec![sample(0.0, &[3.0, 4.0, 0.0])],
            means: None,
        };
        assert_eq!(profile.choices().len(), 4);
        assert_eq!(profile.runs(1), vec![vec![(0.0, 4.0)]]);
        assert_eq!(profile.runs(3), vec![vec![(0.0, 5.0)]]);
    }

    #[test]
    fn numbers_keep_a_few_digits() {
        assert_eq!(plain(0.0), "0");
        assert_eq!(plain(2.5), "2.5");
        assert_eq!(plain(101325.0), "101325");
        assert_eq!(plain(1.0e-7), "1e-7");
        assert_eq!(shown(&[1.0, 2.0, 3.0]), "(1 2 3)");
    }

    /// A 4 × 2 × 1 box with a temperature of `10 x` and a case around it.
    fn case_with_results() -> tempfile::TempDir {
        use vortia_mesh::blocks::structured_box_raw;
        let dir = tempfile::tempdir().unwrap();
        structured_box_raw(
            Aabb {
                min: Vec3::default(),
                max: Vec3::new(4.0, 2.0, 1.0),
            },
            [4, 2, 1],
        )
        .unwrap()
        .write_case(dir.path())
        .unwrap();
        let values: Vec<String> = (0..8).map(|i| format!("{}", 10 * (i % 4))).collect();
        let patches: String = ["xMin", "xMax", "yMin", "yMax", "zMin", "zMax"]
            .iter()
            .map(|p| format!("    {p} {{ type zeroGradient; }}\n"))
            .collect();
        std::fs::create_dir(dir.path().join("0")).unwrap();
        std::fs::write(
            dir.path().join("0/T"),
            format!(
                "FoamFile {{ version 2.0; format ascii; class volScalarField; object T; }}\n\
                 dimensions [0 0 0 1 0 0 0];\n\
                 internalField nonuniform List<scalar> 8({});\n\
                 boundaryField\n{{\n{patches}}}\n",
                values.join(" ")
            ),
        )
        .unwrap();
        dir
    }

    #[test]
    fn a_case_is_read_and_its_latest_field_summed_up() {
        let dir = case_with_results();
        let ctx = Context::default();
        let mut results = Results::default();
        let mut done = false;
        for _ in 0..500 {
            results.update(dir.path(), &ctx);
            if matches!(results.report, Slot::Done(_)) {
                done = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(done, "the field was never summed up");
        assert_eq!(results.times, ["0"]);
        assert_eq!(results.fields, ["T"]);
        assert_eq!(results.field.as_deref(), Some("T"));
        let Slot::Done(Ok(report)) = &results.report else {
            panic!("the report failed");
        };
        // Cells are 0, 10, 20, 30 along x, twice.
        assert_eq!(report.volume.average, vec![15.0]);
        // The line starts on the longest side, through the middle.
        let (start, end, _) = results.line.parse().unwrap();
        assert_eq!(
            (start, end),
            (Vec3::new(0.0, 1.0, 0.5), Vec3::new(4.0, 1.0, 0.5))
        );
    }

    #[test]
    fn a_line_is_swept_around_the_axis_of_a_rotor() {
        let dir = case_with_results();
        let line = (Vec3::new(0.0, -0.5, 0.5), Vec3::new(0.0, -3.5, 0.5));
        let open = || Case::open(dir.path()).unwrap();
        let still = Profile::around(&open(), "0", "T", line, 2).map(|_| ());
        assert!(still.unwrap_err().contains("nothing in this case turns"));
        std::fs::write(
            dir.path().join("0/U"),
            "FoamFile { version 2.0; format ascii; class volVectorField; object U; }\n\
             dimensions [0 1 -1 0 0 0 0];\ninternalField uniform (2 0 1);\nboundaryField\n{\n\
             \".*\" { type noSlip; }\n\
             zMax { type rotatingWallVelocity; origin (0 0 0); axis (0 0 1); omega 5; value \
             uniform (0 0 0); }\n}\n",
        )
        .unwrap();
        // The line is outside the box; the circles of its ends are not. The far one goes through
        // the third cell and the fourth, that are at 20 and 30.
        let means = Profile::around(&open(), "0", "T", line, 2).unwrap();
        assert_eq!(means.choices(), ["T"]);
        let [(near, a), (far, b)] = means.runs(0)[0][..] else {
            panic!("two points");
        };
        assert_eq!((near, far, a), (0.0, 3.0, 0.0));
        assert!(b > 20.0 && b < 30.0, "{b}");
        let (ok, message) = save_csv(dir.path(), &means);
        assert!(ok, "{message}");
        assert_eq!(message, "Saved to postProcessing/around/0/T.csv.");

        // Over a quarter of a turn, 2 m/s along x go away from the axis at 4/π and against the
        // turn at as much.
        let means = Profile::around(&open(), "0", "U", line, 2).unwrap();
        assert_eq!(means.choices().len(), 4);
        let part = |choice: usize| means.runs(choice)[0][0].1;
        let quarter = 4.0 / std::f64::consts::PI;
        assert!((part(0) - quarter).abs() < 1.0e-3 && (part(1) + quarter).abs() < 1.0e-3);
        assert!((part(2) - 1.0).abs() < 1.0e-12);
    }

    #[test]
    fn a_line_is_sampled_and_saved_where_the_case_keeps_such_things() {
        let dir = case_with_results();
        let case = Case::open(dir.path()).unwrap();
        let line = (Vec3::new(0.5, 1.0, 0.5), Vec3::new(3.5, 1.0, 0.5));
        let profile = Profile::take(&case, "0", "T", line, 4).unwrap();
        assert_eq!(
            profile.runs(0),
            vec![vec![(0.0, 0.0), (1.0, 10.0), (2.0, 20.0), (3.0, 30.0)]]
        );
        let (ok, message) = save_csv(dir.path(), &profile);
        assert!(ok, "{message}");
        assert_eq!(message, "Saved to postProcessing/line/0/T.csv.");
        let text = std::fs::read_to_string(dir.path().join("postProcessing/line/0/T.csv")).unwrap();
        assert!(text.starts_with("distance,x,y,z,cell,T\n"), "{text}");
        assert_eq!(text.lines().count(), 5);
        assert!(Profile::take(&case, "0", "nothere", line, 4).is_err());
    }

    #[test]
    fn a_probe_outside_the_mesh_has_no_cell() {
        let dir = case_with_results();
        let case = Case::open(dir.path()).unwrap();
        let inside = Probe::read(&case, "0", "T", Vec3::new(2.5, 0.5, 0.5)).unwrap();
        assert_eq!(inside.value, vec![20.0]);
        let outside = Probe::read(&case, "0", "T", Vec3::new(9.0, 0.5, 0.5)).unwrap();
        assert!(outside.cell.is_none());
    }

    #[test]
    fn the_tab_draws_while_it_reads_and_when_it_cannot() {
        let ctx = Context::default();
        let draw = |dir: &Path, results: &mut Results| {
            let p = super::super::palette(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                for card in [
                    Card::Overview,
                    Card::Openings,
                    Card::Walls,
                    Card::Probe,
                    Card::Line,
                    Card::Section,
                    Card::Forces,
                    Card::Surface,
                    Card::Compare,
                ] {
                    ui.push_id(card as usize, |ui| analysis(ui, &p, dir, results, card));
                }
            });
            out.textures_delta.clear();
        };
        // A folder with no mesh: the reason shows instead of a table.
        let empty = tempfile::tempdir().unwrap();
        let mut results = Results::default();
        for _ in 0..300 {
            draw(empty.path(), &mut results);
            if matches!(results.case, Slot::Done(_)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(results.case, Slot::Done(Err(_))));

        let dir = case_with_results();
        let mut results = Results::default();
        for _ in 0..300 {
            draw(dir.path(), &mut results);
            if matches!(results.report, Slot::Done(_)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(results.report, Slot::Done(Ok(_))));
        draw(dir.path(), &mut results);
    }
}
