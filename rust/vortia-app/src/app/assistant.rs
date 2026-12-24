// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI assistant in the window: the suite's shared chat (`nodalia-assistant`, from
//! nodalia-design `packages/assistant`) and what it can do in Vortia.
//!
//! The component draws the title-bar button, the panel and the Preferences page, keeps the
//! person's provider, model and key, and runs the loop with the model. This module is its hands:
//! one set of tools over the same pages the person uses, for the chat and, when they allow it in
//! Preferences, for their own agents over MCP. What it makes is on screen, and each change is a
//! step it can take back.

mod calculate;
mod flow;
mod input;
mod results;
mod schema;
mod structure;
mod study;
mod view;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Context, Frame, Margin, Rect, Ui, ViewportCommand};
use nodalia_assistant::{Assistant, Host, Lang, ToolOutput, ToolSpec};
use nodalia_theme::component::WINDOW_GAP;
use nodalia_theme::engineering::{Look, home_look, preferences::Cx};
use nodalia_theme::for_egui;
use serde_json::{Value, json};

use super::{Dialog, Screen, VortiaApp, newcase, preferences};
use crate::i18n::{self, tr, trf};
use crate::project::Study;
use crate::structures::{Outcome as FrameOutcome, Structures};

/// The title bar's button, as tall as the bar's own.
const BUTTON: f32 = 30.0;
/// The steps kept to take back.
const HISTORY: usize = 200;
/// How long the answer of a turn that was stopped is worth keeping.
/// How long `case_results` waits for a run before it says how it goes. A program outside gives up
/// on a tool that takes two minutes.
const RUN_PATIENCE: Duration = Duration::from_secs(90);
const STALE_READ: Duration = Duration::from_secs(60);
const STALE_CASE: Duration = Duration::from_secs(600);

/// The window's assistant. It is made on the first frame after [`VortiaApp::enable_assistant`]:
/// making one reads the person's saved choices and asks the keychain, which a test must not do.
pub(super) struct Runtime {
    wanted: bool,
    assistant: Option<Assistant>,
    history: Vec<Step>,
    /// The steps that fell off the start of the history.
    dropped: usize,
    job: Option<Job>,
    shot: Option<view::Shot>,
    /// Since when `case_results` waits for the run.
    waiting: Option<Instant>,
    /// Where the work is drawn: the window without its title bar and without the chat.
    content: Rect,
    /// The pixels of a point in the picture of the window.
    scale: f32,
    /// Where new cases go.
    cases: PathBuf,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            wanted: false,
            assistant: None,
            history: Vec::new(),
            dropped: 0,
            job: None,
            shot: None,
            waiting: None,
            content: Rect::NOTHING,
            scale: 1.0,
            cases: newcase::NewCase::default_base(),
        }
    }
}

/// What a worker thread made: an answer, and the case it wrote when it wrote one.
struct Done {
    folder: Option<PathBuf>,
    value: Value,
}

/// Work off the UI thread for one call, which is made when it ends.
struct Job {
    key: String,
    rx: Receiver<Result<Done, String>>,
    done: Option<Result<Done, String>>,
    asked: Instant,
    keep: Duration,
}

impl Job {
    fn start(
        key: String,
        keep: Duration,
        ctx: &Context,
        work: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            paint_soon(&wake);
        });
        Self {
            key,
            rx,
            done: None,
            asked: Instant::now(),
            keep,
        }
    }

    fn finished(&mut self) -> bool {
        if self.done.is_none() {
            self.done = match self.rx.try_recv() {
                Ok(done) => Some(done),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("the work stopped unexpectedly".to_owned()))
                }
            };
        }
        self.done.is_some()
    }
}

/// A file a step changed, whole on both sides, so that taking it back is exact.
struct WholeFile {
    path: PathBuf,
    before: String,
    after: String,
}

/// The page of a module on Home, with what the person or the assistant put in it.
#[derive(Clone, PartialEq)]
enum Page {
    None,
    Structure { text: String, file: String },
    Study(Box<Study>, Option<PathBuf>),
}

/// What the window shows, as far as a step can change it.
#[derive(Clone, PartialEq)]
struct Shown {
    page: Page,
    case: Option<PathBuf>,
}

/// One change, to take back.
struct Step {
    before: Shown,
    after: Shown,
    home: bool,
    file: Option<WholeFile>,
}

/// Paints even while the window is hidden, which is when an agent works alone.
fn paint_soon(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
    ctx.request_repaint();
}

/// The language the component speaks.
fn lang() -> Lang {
    match i18n::current() {
        i18n::Lang::Es => Lang::from_code("es"),
        i18n::Lang::En => Lang::from_code("en"),
    }
}

fn office_look(look: &Look) -> nodalia_theme::office::Look {
    home_look(look)
}

impl VortiaApp {
    /// Turns on the assistant (the desktop app does).
    pub fn enable_assistant(&mut self) {
        self.assistant_rt.wanted = true;
    }

    /// Uses this assistant instead of one with the person's saved choices.
    pub fn set_assistant(&mut self, assistant: Assistant) {
        self.assistant_rt.assistant = Some(assistant);
    }

    /// Whether the window offers the chat: the person did not turn it off.
    pub(super) fn assistant_offered(&self) -> bool {
        self.assistant_rt
            .assistant
            .as_ref()
            .is_some_and(|a| a.settings.enabled)
    }

    /// Opens or closes the chat, or shows the page that turns it on when it is off.
    pub(super) fn toggle_assistant(&mut self) {
        if !self.assistant_offered() {
            self.pref_section = preferences::Section::Assistant;
            self.dialog = Some(Dialog::Preferences);
            return;
        }
        if let Some(a) = &mut self.assistant_rt.assistant {
            a.open = !a.open;
        }
    }

    /// Runs `f` with the assistant and its hands on the app. The assistant lives in the app and
    /// its host borrows the app, so it is taken out for the duration.
    fn with_assistant<R>(
        &mut self,
        ctx: &Context,
        f: impl FnOnce(&mut Assistant, &mut dyn Host) -> R,
    ) -> Option<R> {
        let mut assistant = self.assistant_rt.assistant.take()?;
        assistant.lang = lang();
        let result = f(&mut assistant, &mut Hands { app: self, ctx });
        self.assistant_rt.assistant = Some(assistant);
        Some(result)
    }

    /// Once a frame: makes the assistant when it is wanted, runs the model's pending calls,
    /// moves its answer along and answers the person's own agents.
    pub(super) fn assistant_tick(&mut self, ctx: &Context) {
        if self.assistant_rt.wanted && self.assistant_rt.assistant.is_none() {
            let waker = ctx.clone();
            let assistant = Assistant::for_app("vortia", Arc::new(move || paint_soon(&waker)));
            self.assistant_rt.assistant =
                Some(assistant.reachable_as("vortia", env!("CARGO_PKG_VERSION")));
        }
        if self
            .with_assistant(ctx, |a, host| a.poll(host))
            .unwrap_or(false)
        {
            paint_soon(ctx);
        }
    }

    /// The title bar's button, which opens and closes the chat.
    pub(super) fn assistant_button(&mut self, ui: &mut Ui, look: &Look) {
        if !self.assistant_offered() {
            return;
        }
        let Some(a) = &mut self.assistant_rt.assistant else {
            return;
        };
        a.lang = lang();
        let label = a.lang.t("Assistant");
        nodalia_assistant::ui::button_sized(ui, &office_look(look), a, BUTTON)
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    }

    /// The chat, an island at the right edge beside whatever the window shows.
    pub(super) fn assistant_panel(&mut self, ui: &mut Ui, ctx: &Context, look: &Look) {
        let open = self.assistant_rt.assistant.as_ref().is_some_and(|a| a.open);
        if open && self.assistant_offered() {
            let gap = WINDOW_GAP as i8;
            let margin = Margin {
                left: 0,
                right: gap,
                top: 0,
                bottom: gap,
            };
            let fill = for_egui::color(look.palette.surface_window);
            let mut preferences = false;
            egui::Panel::right("vortia_assistant")
                .exact_size(nodalia_assistant::ui::PANEL_WIDTH + WINDOW_GAP)
                .show_separator_line(false)
                .frame(Frame::NONE.fill(fill).inner_margin(margin))
                .show(ui, |ui| {
                    let shown = self.with_assistant(ctx, |a, host| {
                        nodalia_assistant::ui::panel(ui, &office_look(look), a, host)
                    });
                    preferences = shown.is_some_and(|o| o.open_preferences);
                });
            if preferences {
                self.pref_section = preferences::Section::Assistant;
                self.dialog = Some(Dialog::Preferences);
            }
        }
        self.assistant_rt.content = ui.available_rect_before_wrap();
        self.assistant_rt.scale = ctx.pixels_per_point();
    }

    /// The Assistant section of Preferences.
    pub(super) fn assistant_preferences(&mut self, ui: &mut Ui, cx: &Cx) {
        let look = super::shell::look_of(ui.ctx());
        let words = format!(
            "{} {}",
            tr("AI provider, model and API key"),
            tr("Your own agents over MCP")
        );
        cx.block(ui, &words, |ui| match &mut self.assistant_rt.assistant {
            Some(a) => {
                a.lang = lang();
                nodalia_assistant::ui::preferences_page(ui, &office_look(&look), a, "Vortia");
            }
            None => {
                ui.label(tr("The assistant is not available here."));
            }
        });
    }

    fn shown(&self) -> Shown {
        let page = if let Some(p) = self.structures.as_ref().filter(|p| !p.start) {
            Page::Structure {
                text: p.text.clone(),
                file: p.file.clone(),
            }
        } else if let Some(p) = self.heat.as_ref().filter(|p| !p.start) {
            Page::Study(Box::new(Study::Heat(p.setup.clone())), p.file.clone())
        } else if let Some(p) = self.stress.as_ref().filter(|p| !p.start) {
            Page::Study(Box::new(Study::Stress(p.setup.clone())), p.file.clone())
        } else if let Some(p) = self.solids.as_ref().filter(|p| !p.start) {
            Page::Study(Box::new(Study::Solids(p.setup.clone())), p.file.clone())
        } else {
            Page::None
        };
        let case = match &self.screen {
            Screen::Case(case) => Some(case.dir.clone()),
            Screen::Welcome => None,
        };
        Shown { page, case }
    }

    /// Takes back one step. False, with nothing changed, when the person has worked on it since.
    fn take_back(&mut self, step: &Step) -> bool {
        if self.shown() != step.after || !flow::put_back(self, step) {
            return false;
        }
        if step.before.case != step.after.case {
            if matches!(&self.screen, Screen::Case(c) if c.running() || c.pending_edits()) {
                return false;
            }
            match &step.before.case {
                Some(dir) => {
                    if self.open_case(&dir.clone()).is_err() {
                        self.screen = Screen::Welcome;
                    }
                }
                None => self.screen = Screen::Welcome,
            }
        }
        if step.before.page != step.after.page {
            match step.before.page.clone() {
                Page::None => self.clear_pages(),
                Page::Study(study, file) => self.show_study(*study, file),
                Page::Structure { text, file } => {
                    self.clear_pages();
                    let mut page = Structures::new("");
                    page.load_text(text);
                    page.file = file;
                    self.structures = Some(page);
                }
            }
        }
        self.home = step.home;
        true
    }
}

/// The app as the assistant works on it.
struct Hands<'a> {
    app: &'a mut VortiaApp,
    ctx: &'a Context,
}

impl Hands<'_> {
    /// Runs a tool that changes something, and keeps the step to take it back.
    fn change(
        &mut self,
        f: impl FnOnce(&mut VortiaApp) -> Result<(Value, Option<WholeFile>), String>,
    ) -> Result<Value, String> {
        let (before, home) = (self.app.shown(), self.app.home);
        let (value, file) = f(self.app)?;
        let after = self.app.shown();
        if before != after || file.is_some() {
            let rt = &mut self.app.assistant_rt;
            rt.history.push(Step {
                before,
                after,
                home,
                file,
            });
            if rt.history.len() > HISTORY {
                rt.history.remove(0);
                rt.dropped += 1;
            }
        }
        Ok(value)
    }

    /// The answer of the work done off the thread for this call, or the work itself when nobody
    /// asked whether it was ready.
    fn outcome(
        &mut self,
        key: &str,
        now: impl FnOnce(&mut VortiaApp) -> Result<Done, String>,
    ) -> Result<Done, String> {
        match self.app.assistant_rt.job.take() {
            Some(Job {
                key: of,
                done: Some(done),
                ..
            }) if of == key => done,
            _ => now(self.app),
        }
    }

    /// Whether the work for `key` has ended, starting it when it has not been.
    fn working(
        &mut self,
        key: &str,
        keep: Duration,
        start: impl FnOnce(&mut VortiaApp) -> Result<Work, String>,
    ) -> bool {
        let rt = &mut self.app.assistant_rt;
        if let Some(job) = rt.job.as_mut().filter(|j| j.key == key) {
            let finished = job.finished();
            if !finished || job.asked.elapsed() < job.keep {
                return finished;
            }
        }
        rt.job = None;
        // What cannot start is said by the call itself.
        let Ok(work) = start(self.app) else {
            return true;
        };
        self.app.assistant_rt.job = Some(Job::start(key.to_owned(), keep, self.ctx, work));
        false
    }
}

type Work = Box<dyn FnOnce() -> Result<Done, String> + Send>;

fn key_of(tool: &str, input: &Value) -> String {
    format!("{tool} {input}")
}

/// The work of `case_results`: reading the case on screen.
fn reading(app: &mut VortiaApp, input: &Value) -> Result<Work, String> {
    let case = flow::case(app)?;
    let dir = results::folder(case, input)?;
    let status = results::status(case);
    let input = input.clone();
    Ok(Box::new(move || results::read(&dir, &input, status)))
}

/// Whether `case_results` only wants to know how the run goes.
fn only_status(input: &Value) -> bool {
    input.get("wait").and_then(Value::as_bool) == Some(false)
}

impl Host for Hands<'_> {
    fn app_name(&self) -> &str {
        "Vortia"
    }

    fn guide(&self) -> String {
        schema::GUIDE.to_owned()
    }

    fn context(&mut self) -> Result<Value, String> {
        let shown = self.app.shown();
        let page = match &shown.page {
            Page::None => Value::Null,
            Page::Structure { text, .. } => {
                let state = self.app.structures.as_ref().map(|p| match &p.outcome {
                    FrameOutcome::Solved(_) | FrameOutcome::Space(_) => "solved".to_owned(),
                    FrameOutcome::Failed(why) => why.clone(),
                    _ => "not solved yet".to_owned(),
                });
                json!({"structure": input::head(text, 20_000), "state": state})
            }
            Page::Study(study, _) => {
                json!({"study": study.to_json().unwrap_or_else(Value::String)})
            }
        };
        let case = match &self.app.screen {
            Screen::Case(case) => {
                let summary = case.summary.clone().unwrap_or_default();
                let mut about = flow::about(&case.dir, &summary);
                input::add(&mut about, "status", results::status(case));
                about
            }
            Screen::Welcome => Value::Null,
        };
        Ok(json!({
            "on_screen": if self.app.home || shown.case.is_none() { "home" } else { "case" },
            "page": page,
            "case": case,
        }))
    }

    fn tools(&self) -> Vec<ToolSpec> {
        schema::tools()
    }

    fn ready(&mut self, tool: &str, input: &Value) -> bool {
        match tool {
            "study_results" => study::settled(self.app, self.ctx),
            "create_flow_case" => self.working(&key_of(tool, input), STALE_CASE, |app| {
                let plan = flow::plan(app, input)?;
                Ok(Box::new(move || flow::make(plan)))
            }),
            "case_results" if !only_status(input) => {
                if matches!(&self.app.screen, Screen::Case(case) if case.running()) {
                    let since = self
                        .app
                        .assistant_rt
                        .waiting
                        .get_or_insert_with(Instant::now);
                    return since.elapsed() > RUN_PATIENCE;
                }
                self.app.assistant_rt.waiting = None;
                self.working(&key_of(tool, input), STALE_READ, |app| reading(app, input))
            }
            "view" => view::ready(self.app, self.ctx, input),
            _ => true,
        }
    }

    fn call(&mut self, tool: &str, input: &Value) -> Result<Value, String> {
        match tool {
            "list_calculators" => calculate::list(input),
            "calculate" => calculate::run(input),
            "build_structure" => self.change(|app| Ok((structure::build(app, input)?, None))),
            "analyse_structure" => structure::analyse(self.app, input),
            "study_plate" => self.change(|app| Ok((study::plate(app, input)?, None))),
            "study_solid" => self.change(|app| Ok((study::solid(app, input)?, None))),
            "study_results" => study::results(self.app, input),
            "create_flow_case" => {
                let done = self.outcome(&key_of(tool, input), |app| {
                    flow::make(flow::plan(app, input)?)
                })?;
                self.change(|app| {
                    let folder = done.folder.ok_or("the case has no folder")?;
                    flow::open_folder(app, &folder).map_err(|why| {
                        format!(
                            "the case is made, in {}, but not open: {why}",
                            folder.display()
                        )
                    })?;
                    Ok((done.value, None))
                })
            }
            "list_cases" => Ok(flow::list(self.app)),
            "open_case" => self.change(|app| Ok((flow::open(app, input)?, None))),
            "read_case" => flow::read(self.app, input),
            "edit_case" => self.change(|app| {
                let (value, file) = flow::edit(app, input)?;
                Ok((value, Some(file)))
            }),
            "run_case" => {
                self.app.assistant_rt.waiting = None;
                flow::run(self.app, self.ctx)
            }
            "stop_case" => flow::stop(self.app),
            "case_results" => {
                if only_status(input) {
                    return Ok(json!({"status": results::status(flow::case(self.app)?)}));
                }
                if self.app.assistant_rt.waiting.take().is_some() {
                    return Ok(json!({
                        "status": results::status(flow::case(self.app)?),
                        "next": "it is still running: call case_results again to go on waiting, \
                                 or stop_case and read what it has written",
                    }));
                }
                let done = self.outcome(&key_of(tool, input), |app| reading(app, input)?())?;
                Ok(done.value)
            }
            other => Err(format!("Vortia has no tool \"{other}\"")),
        }
    }

    fn call_rich(&mut self, tool: &str, input: &Value) -> Result<ToolOutput, String> {
        if tool == "view" {
            return view::picture(self.app, input);
        }
        self.call(tool, input).map(ToolOutput::from)
    }

    fn review(&mut self) -> Option<String> {
        review(self.app)
    }

    fn describe(&self, tool: &str, input: &Value) -> Option<String> {
        let word = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
        Some(match tool {
            "list_calculators" => tr("Look through the calculators").to_owned(),
            "calculate" => {
                let title = vortia_eng::calc::find(word("id")).map_or(word("id"), |t| tr(t.title));
                trf("Calculate: {}", &[&title])
            }
            "build_structure" => tr("Build and solve a structure").to_owned(),
            "analyse_structure" => tr("Analyse the structure").to_owned(),
            "study_plate" if word("kind") == "heat" => {
                tr("Set up the heat study of a plate").to_owned()
            }
            "study_plate" => tr("Set up the stress study of a plate").to_owned(),
            "study_solid" => tr("Set up the study of a solid").to_owned(),
            "study_results" => tr("Read the results of the study").to_owned(),
            "create_flow_case" => trf("Create the flow case {}", &[&word("name")]),
            "list_cases" => tr("Look at the cases there are").to_owned(),
            "open_case" => trf("Open the case {}", &[&word("case")]),
            "read_case" if word("file").is_empty() => tr("Read the case").to_owned(),
            "read_case" => trf("Read {}", &[&word("file")]),
            "edit_case" => trf("Change {}", &[&word("file")]),
            "run_case" => tr("Run the case").to_owned(),
            "stop_case" => tr("Stop the run").to_owned(),
            "case_results" => tr("Read the results of the case").to_owned(),
            "view" => tr("Look at the screen").to_owned(),
            _ => return None,
        })
    }

    fn suggestions(&self, _lang: Lang) -> Vec<String> {
        [
            tr("Size a 6 m steel beam that carries 12 kN/m and check its deflection"),
            tr("Find the stress around a 20 mm hole in a plate pulled with 50 kN"),
            tr("Work out the lift and the drag of a NACA 2412 at 5 degrees"),
            tr("Design a converging-diverging nozzle for Mach 2"),
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn undo_depth(&mut self) -> usize {
        self.app.assistant_rt.dropped + self.app.assistant_rt.history.len()
    }

    fn undo(&mut self, steps: usize) -> Result<(), String> {
        for _ in 0..steps {
            let Some(step) = self.app.assistant_rt.history.pop() else {
                return Ok(());
            };
            if !self.app.take_back(&step) {
                self.app.assistant_rt.history.push(step);
                return Err(tr(
                    "It was changed after the assistant worked on it, so it stays as it is.",
                )
                .to_owned());
            }
        }
        Ok(())
    }
}

/// What is wrong with the work on screen, for the model to look at before it says it is done.
fn review(app: &VortiaApp) -> Option<String> {
    let mut found: Vec<String> = Vec::new();
    let mut weak = |safety: Option<f64>| {
        if let Some(s) = safety.filter(|s| *s < 1.0) {
            found.push(format!(
                "the safety factor against yield is {s:.2}: the part yields under this load"
            ));
        }
    };
    if let Some(page) = &app.stress
        && let crate::stress::Outcome::Solved(s) = &page.outcome
    {
        weak(s.safety());
    }
    if let Some(page) = &app.solids
        && let crate::solids::Outcome::Solved(s) = &page.outcome
    {
        weak(s.safety());
    }
    let failed = [
        app.heat.as_ref().and_then(|p| match &p.outcome {
            crate::heat::Outcome::Failed(why) => Some(why),
            _ => None,
        }),
        app.stress.as_ref().and_then(|p| match &p.outcome {
            crate::stress::Outcome::Failed(why) => Some(why),
            _ => None,
        }),
        app.solids.as_ref().and_then(|p| match &p.outcome {
            crate::solids::Outcome::Failed(why) => Some(why),
            _ => None,
        }),
        app.structures.as_ref().and_then(|p| match &p.outcome {
            FrameOutcome::Failed(why) => Some(why),
            _ => None,
        }),
    ];
    for why in failed.into_iter().flatten().filter(|w| !w.is_empty()) {
        found.push(format!("what is on screen did not solve: {why}"));
    }
    if let Screen::Case(case) = &app.screen
        && !app.home
    {
        if let Some(crate::session::Outcome::Failed(why)) = &case.outcome {
            found.push(format!("the run failed: {why}"));
        }
        if let Some(trouble) = case.residuals.trouble() {
            found.push(results::trouble_text(&trouble));
        }
        if case.outcome == Some(crate::session::Outcome::Done)
            && case.report.as_ref().is_some_and(|r| !r.is_converged())
        {
            found.push(
                "the run ended without converging: its numbers are not to be relied on".to_owned(),
            );
        }
    }
    (!found.is_empty()).then(|| found.join("\n"))
}

#[cfg(test)]
mod tests;
