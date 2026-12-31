// SPDX-License-Identifier: GPL-3.0-or-later
//! Home: every kind of study to start, what was opened last, and the other apps of the suite. The
//! pages that start a study (a flow, a module's list) are drawn beside the same navigation.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Local, Timelike};
use eframe::egui::{self, Context, Key, RichText, TextureId};
use nodalia_suite::others::Others;
use nodalia_theme::engineering::home::{self as page, Document, File, Nav};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{for_egui, icons};

use super::newcase::{self, NewCase};
use super::recent_thumbs::Recent;
use super::shell::Cmd;
use super::workspace::Mode;
use super::{Dialog, Screen, VortiaApp};
use crate::i18n::{tr, trf};

/// The most recent files a page lists.
const RECENT_SHOWN: usize = 8;

/// What Home keeps between frames.
#[derive(Default)]
pub(super) struct Start {
    /// The other apps of the suite. `None` keeps Home to Vortia, as in tests.
    suite: Option<Others>,
    /// The frame Home was last shown in: one that does not follow it is Home opening again.
    shown: Option<u64>,
}

impl Start {
    pub(super) fn new(with_suite: bool) -> Self {
        Self {
            suite: with_suite.then(|| Others::new("vortia")),
            shown: None,
        }
    }

    /// Once each frame Home is on screen.
    fn begin(&mut self, ctx: &Context) {
        let frame = ctx.cumulative_frame_nr();
        if let Some(suite) = &mut self.suite {
            if self.shown.is_some_and(|last| last + 1 < frame) {
                suite.ask_again();
            }
            let wake = ctx.clone();
            suite.poll(move || wake.request_repaint());
        }
        self.shown = Some(frame);
    }
}

/// A time a file has, as people say it, by the clock of this computer.
fn when(secs: u64, now: DateTime<Local>) -> String {
    let at = i64::try_from(secs)
        .ok()
        .and_then(|s| DateTime::from_timestamp(s, 0));
    let Some(at) = at.map(|at| at.with_timezone(&now.timezone())) else {
        return String::new();
    };
    let time = at.format("%H:%M");
    match (now.date_naive() - at.date_naive()).num_days() {
        0 => trf("Today, {}", &[&time]),
        1 => trf("Yesterday, {}", &[&time]),
        _ => at.format("%Y-%m-%d").to_string(),
    }
}

/// When a file or a case last changed (empty when that can't be read).
fn modified(path: &Path, now: DateTime<Local>) -> String {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| when(d.as_secs(), now))
        .unwrap_or_default()
}

/// The folder of `path`, short: the person's own folder is `~`.
fn folder(path: &Path) -> String {
    let Some(dir) = path.parent() else {
        return String::new();
    };
    let own = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let own = std::env::var_os(own)
        .filter(|own| !own.is_empty())
        .map(PathBuf::from);
    match own.and_then(|own| dir.strip_prefix(own).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => dir.display().to_string(),
    }
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        5..12 => tr("Good morning"),
        12..20 => tr("Good afternoon"),
        _ => tr("Good evening"),
    }
}

/// The icon of another app of the suite.
fn app_icon(ctx: &Context, id: &str) -> Option<TextureId> {
    use nodalia_app_icon::{Style, apps};
    let art = match id {
        "torno" => &apps::TORNO,
        "forja" => &apps::FORJA,
        "abaco" => &apps::ABACO,
        "circuito" => &apps::CIRCUITO,
        "codigo" => &apps::CODIGO,
        _ => return None,
    };
    nodalia_app_icon::texture(ctx, art, Style::Face, 20.0).map(|icon| icon.id())
}

/// The outline a recent file has where its picture is missing.
fn sign(path: &Path) -> &'static str {
    let is = |of: &str| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(crate::project::extension(of)))
    };
    if !super::studies::is_file(path) {
        "mesh"
    } else if is("heat") {
        "temperature"
    } else if is("stress") {
        "stretch"
    } else if is("solids") {
        "cube"
    } else {
        "triangle"
    }
}

/// How a page asks for a file to open.
pub(super) enum Open {
    Path(PathBuf),
    /// The window that picks a file, or a case folder.
    Pick {
        folder: bool,
    },
}

/// The recent files, as pictures or as rows. Nothing at all before there is one: a page starts
/// with what can be done, not with an empty place.
pub(super) fn recents(
    ui: &mut egui::Ui,
    look: &Look,
    files: &[&Recent],
    rows: &mut bool,
) -> Option<Open> {
    if files.is_empty() {
        return None;
    }
    let files = files.get(..RECENT_SHOWN).unwrap_or(files);
    let now = Local::now();
    let faces: Vec<(String, String, String)> = files
        .iter()
        .map(|f| {
            let name = f.path.file_name().map_or_else(
                || f.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            (name, folder(&f.path), modified(&f.path, now))
        })
        .collect();
    let mut view = None;
    let picked = page::section(
        ui,
        look,
        tr("Recent"),
        |ui| {
            let choices = [("grid", tr("Grid")), ("list", tr("List"))];
            let current = if *rows { "list" } else { "grid" };
            view = page::switch(ui, look, current, &choices, |_, _| {});
        },
        |ui| {
            if *rows {
                let list: Vec<File> = faces
                    .iter()
                    .map(|(name, place, when)| File {
                        app: None,
                        name,
                        place,
                        when,
                        note: "",
                    })
                    .collect();
                return page::files(ui, look, &list, |_, _| {});
            }
            let details: Vec<String> = faces
                .iter()
                .map(|(_, place, when)| match when.is_empty() {
                    true => place.clone(),
                    false => format!("{when} · {place}"),
                })
                .collect();
            let list: Vec<Document> = files
                .iter()
                .zip(&faces)
                .zip(&details)
                .map(|((file, (name, ..)), detail)| Document {
                    name,
                    detail,
                    picture: file.picture,
                    icon: sign(&file.path),
                    app: None,
                })
                .collect();
            page::documents(ui, look, &list, |_, _| {})
        },
    );
    if let Some(view) = view {
        *rows = view == "list";
    }
    let file = picked.and_then(|i| files.get(i))?;
    Some(Open::Path(file.path.clone()))
}

/// The last row of a page: a path to type, and the windows that pick a file or a case folder.
pub(super) fn open_row(ui: &mut egui::Ui, look: &Look, path: &mut String) -> Option<Open> {
    let mut asked = None;
    page::section(
        ui,
        look,
        tr("Open"),
        |_| {},
        |ui| {
            ui.horizontal(|ui| {
                let room = (ui.available_width() - 330.0).clamp(160.0, 560.0);
                let field = ui.add(
                    egui::TextEdit::singleline(path)
                        .frame(crate::app::field(ui))
                        .hint_text(tr("File or case folder"))
                        .desired_width(room),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if enter && !path.trim().is_empty() {
                    asked = Some(Open::Path(PathBuf::from(path.trim())));
                }
                if ui.button(tr("Open a file…")).clicked() {
                    asked = Some(Open::Pick { folder: false });
                }
                if ui.button(tr("Open a case folder…")).clicked() {
                    asked = Some(Open::Pick { folder: true });
                }
            });
        },
    );
    asked
}

/// What went wrong with what was asked last, under the page's first lines.
pub(super) fn notice(ui: &mut egui::Ui, look: &Look, text: Option<&str>) {
    let Some(text) = text else {
        return;
    };
    let ink = for_egui::color(look.palette.status_danger_fg);
    ui.add(egui::Label::new(RichText::new(text).font(eng::body()).color(ink)).wrap());
    ui.add_space(14.0);
}

/// What a click on a page of Home asked for.
enum Go {
    New(Mode),
    Drawing,
    Open(Open),
    SuiteFile(usize),
    Module(&'static str, super::module_start::Pick),
    Create,
}

/// The kinds of study Home starts, and a drawing that can be studied in any of them.
fn starts(ui: &mut egui::Ui, look: &Look) -> Option<Go> {
    let modes = [
        Mode::Fluids,
        Mode::Structures,
        Mode::Heat,
        Mode::Stress,
        Mode::Solids,
    ];
    let p = &look.palette;
    let (ink, accent) = (
        for_egui::color(p.text_primary),
        for_egui::color(p.accent_default),
    );
    let art = |name: &'static str| {
        move |painter: &egui::Painter, at: egui::Rect| {
            if let Some(drawing) = icons::suite::get(name) {
                icons::suite::paint_color_drawing(painter, at, drawing, ink, accent);
            }
        }
    };
    let words = modes
        .map(Mode::entry)
        .into_iter()
        .map(|e| (e.icon, e.name, e.line))
        .chain([(
            "module-draft",
            tr("CAD drawing"),
            tr("To study in any of them"),
        )]);
    let cards: Vec<_> = words
        .map(|(icon, name, line)| (art(icon), name, line))
        .collect();
    let list: Vec<page::Start> = cards
        .iter()
        .map(|(art, name, detail)| page::Start { art, name, detail })
        .collect();
    let picked = page::section(
        ui,
        look,
        tr("New"),
        |_| {},
        |ui| page::starts(ui, look, &list, |_, _| {}),
    )?;
    Some(modes.get(picked).map_or(Go::Drawing, |mode| Go::New(*mode)))
}

/// What the other apps of the suite opened last.
fn suite_files(ui: &mut egui::Ui, look: &Look, suite: Option<&Others>) -> Option<Go> {
    let files = &suite?.found().files;
    if files.is_empty() {
        return None;
    }
    let (ctx, now) = (ui.ctx().clone(), Local::now());
    let faces: Vec<(String, String, String)> = files
        .iter()
        .map(|f| {
            let name = f.path.file_name().unwrap_or_default().to_string_lossy();
            (name.into_owned(), folder(&f.path), when(f.at, now))
        })
        .collect();
    let list: Vec<File> = files
        .iter()
        .zip(&faces)
        .map(|(f, (name, place, when))| File {
            app: app_icon(&ctx, f.app.id),
            name,
            place,
            when,
            note: f.app.name,
        })
        .collect();
    page::section(
        ui,
        look,
        tr("From the Engineering suite"),
        |_| {},
        |ui| page::files(ui, look, &list, |_, _| {}),
    )
    .map(Go::SuiteFile)
}

impl VortiaApp {
    /// Puts a case or a study at the top of the recent list, here and in the rest of the suite.
    pub(super) fn remember(&mut self, path: &Path) {
        self.prefs.remember(path);
        if self.start.suite.is_some() {
            let now = std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            Others::note("vortia", path, now);
        }
    }

    /// The window without a case: a studio, the workspace of a module, or Home and its pages.
    pub(super) fn home_page(&mut self, ui: &mut egui::Ui, ctx: &Context, look: &Look) {
        // A drawn region or a modelled part takes the window as a studio.
        let mut create = false;
        let mut go = None;
        if self.new_case.as_ref().is_some_and(NewCase::in_studio) {
            if let Some(form) = &mut self.new_case {
                let ask = form.studio(ui, look, &look.palette, self.notice.as_deref());
                create = matches!(ask, newcase::Ask::Create);
            }
        } else if let Some(mode) = self.module_page(ui, ctx, look) {
            if let Some(mode) = mode {
                self.perform(ctx, mode.command());
            }
        } else {
            go = self.nav_page(ui, ctx, look);
        }
        match go {
            Some(Go::New(mode)) => self.perform(ctx, mode.new_study()),
            Some(Go::Drawing) => self.new_drawing(),
            Some(Go::Create) => create = true,
            Some(Go::Module(module, pick)) => self.module_pick(ctx, (module, pick)),
            Some(Go::Open(Open::Pick { folder })) => self.picker = Some(folder),
            Some(Go::Open(Open::Path(path))) => {
                self.notice = None;
                self.open_path(ctx, &path);
                if self.notice.is_none() {
                    self.path_input.clear();
                }
            }
            Some(Go::SuiteFile(i)) => {
                if let Some(Err(message)) = self.start.suite.as_ref().map(|s| s.open_file(i)) {
                    self.notice = Some(message);
                }
            }
            None => {}
        }
        self.save_studies();
        self.send_sketches();
        self.open_cad();
        if create && let Some(form) = &mut self.new_case {
            self.notice = form.create(ctx).err();
        }
        if let Some(made) = self.new_case.as_mut().and_then(NewCase::made) {
            match made.and_then(|dir| self.open_case(&dir)) {
                Ok(()) => self.new_case = None,
                Err(message) => self.notice = Some(message),
            }
        }
    }

    /// The workspace of what is open, which takes the window with the same islands as a case:
    /// a module's study, the engineering tools or a geometry. `None` when nothing of that is
    /// open; otherwise the kind of study asked for, if any.
    fn module_page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &Context,
        look: &Look,
    ) -> Option<Option<Mode>> {
        if self.stl.is_some() {
            return Some(self.geometry(ui, ctx, look));
        }
        if let Some(tools) = &mut self.tools {
            return Some(super::tools::page(ui, look, tools));
        }
        if let Some(state) = self.structures.as_mut().filter(|state| !state.start) {
            return Some(super::structures::page(ui, look, state));
        }
        if let Some(state) = self.heat.as_mut().filter(|state| !state.start) {
            return Some(super::heat::page(ui, look, state));
        }
        if let Some(state) = self.stress.as_mut().filter(|state| !state.start) {
            return Some(super::stress::page(ui, look, state));
        }
        let state = self.solids.as_mut().filter(|state| !state.start)?;
        Some(super::solids::page(ui, look, state))
    }

    /// A geometry or a mesh that was opened to look at.
    fn geometry(&mut self, ui: &mut egui::Ui, ctx: &Context, look: &Look) -> Option<Mode> {
        use super::geometry_page::Asked;
        let busy = matches!(&self.screen, Screen::Case(case) if case.running());
        let view = self.stl.as_mut()?;
        match super::geometry_page::page(ui, look, view, busy, self.notice.as_deref())? {
            Asked::Mode(mode) => {
                self.stl = None;
                return Some(mode);
            }
            Asked::Close => {
                self.stl = None;
                self.notice = None;
                ctx.request_repaint();
            }
            Asked::Case(dir) => match self.open_case(&dir) {
                Ok(()) => {
                    self.stl = None;
                    if let Screen::Case(case) = &mut self.screen {
                        case.tab = super::Tab::Conditions;
                    }
                }
                Err(message) => self.notice = Some(message),
            },
        }
        None
    }

    /// The module whose list of studies is open.
    fn list_open(&self) -> Option<Mode> {
        if self.new_case.is_some() {
            Some(Mode::Fluids)
        } else if self.structures.is_some() {
            Some(Mode::Structures)
        } else if self.heat.is_some() {
            Some(Mode::Heat)
        } else if self.stress.is_some() {
            Some(Mode::Stress)
        } else if self.solids.is_some() {
            Some(Mode::Solids)
        } else {
            None
        }
    }

    /// Home, or a page that starts a study, beside the navigation.
    fn nav_page(&mut self, ui: &mut egui::Ui, ctx: &Context, look: &Look) -> Option<Go> {
        self.start.begin(ctx);
        let open = self.list_open();
        let item = |id, label, icon| Nav::Item {
            id,
            label,
            icon,
            count: "",
        };
        let mut nav = Vec::new();
        if matches!(self.screen, Screen::Case(_)) {
            nav.push(item("back", tr("Back to the case"), "arrow-left"));
        }
        nav.extend([
            item("home", tr("Home"), "home"),
            Nav::Rule,
            item("fluids", tr("Fluids"), "vectors"),
            item("structures", tr("Structures"), "triangle"),
            item("heat", tr("Heat"), "temperature"),
            item("stress", tr("Stress"), "stretch"),
            item("solids", tr("Solids"), "cube"),
            item("tools", tr("Tools"), "calculator"),
        ]);
        let found = self.start.suite.as_ref().map(Others::found);
        if let Some(found) = found.filter(|f| !f.apps.is_empty()) {
            nav.push(Nav::Heading(tr("Engineering")));
            nav.extend(found.apps.iter().map(|(other, _)| Nav::App {
                id: other.id,
                name: other.name,
                icon: app_icon(ctx, other.id),
            }));
        }
        let foot = [
            item("open", tr("Open…"), "folder"),
            item("preferences", tr("Preferences"), "settings"),
            item("shortcuts", tr("Keyboard shortcuts"), "keyboard"),
            item("about", tr("About Vortia"), "info"),
        ];
        let selected = match open {
            Some(Mode::Fluids) => "fluids",
            Some(Mode::Structures) => "structures",
            Some(Mode::Heat) => "heat",
            Some(Mode::Stress) => "stress",
            Some(Mode::Solids) => "solids",
            _ => "home",
        };
        self.pictures
            .thumbs
            .set_enabled(self.prefs.recent_thumbnails);
        let recent = self.pictures.list(ctx, &self.prefs.recent);
        let mut go = None;
        let (new_case, path, rows) = (
            &mut self.new_case,
            &mut self.path_input,
            &mut self.prefs.recent_rows,
        );
        let (said, suite) = (self.notice.as_deref(), self.start.suite.as_ref());
        let was_rows = *rows;
        let picked = page::show(
            ui,
            look,
            &nav,
            &foot,
            Some(selected),
            |_, _| {},
            |ui| {
                if let Some(form) = new_case {
                    if form.in_gallery() {
                        let words = Mode::Fluids.entry();
                        page::greeting(ui, look, words.name, words.line);
                        notice(ui, look, said);
                        form.gallery(ui, look);
                        let cases: Vec<&Recent> = recent
                            .iter()
                            .filter(|r| !super::studies::is_file(&r.path))
                            .collect();
                        go = recents(ui, look, &cases, rows).map(Go::Open);
                        go = open_row(ui, look, path).map(Go::Open).or(go.take());
                    } else if matches!(form.detail(ui, look, said), newcase::Ask::Create) {
                        go = Some(Go::Create);
                    }
                    return;
                }
                if let Some(mode) = open {
                    let mut list = super::module_start::List {
                        recent: &recent,
                        path,
                        rows,
                        notice: said,
                    };
                    go = super::studies::list(ui, look, mode, &mut list)
                        .map(|(m, p)| Go::Module(m, p));
                    return;
                }
                let hour = Local::now().hour();
                let line = tr("Start a study or pick up where you left off.");
                page::greeting(ui, look, greeting(hour), line);
                notice(ui, look, said);
                go = starts(ui, look);
                let all: Vec<&Recent> = recent.iter().collect();
                go = recents(ui, look, &all, rows).map(Go::Open).or(go.take());
                go = suite_files(ui, look, suite).or(go.take());
                go = open_row(ui, look, path).map(Go::Open).or(go.take());
            },
        );
        if was_rows != self.prefs.recent_rows {
            self.save_prefs();
        }
        self.nav_pick(ctx, picked.as_deref());
        go
    }

    fn nav_pick(&mut self, ctx: &Context, picked: Option<&str>) {
        let mode = match picked {
            None => return,
            Some("back") => {
                self.home = false;
                return;
            }
            Some("home") => {
                self.new_case = None;
                self.structures = None;
                self.heat = None;
                self.stress = None;
                self.solids = None;
                self.notice = None;
                return;
            }
            Some("open") => return self.perform(ctx, Cmd::Open),
            Some("preferences") => return self.dialog = Some(Dialog::Preferences),
            Some("shortcuts") => return self.dialog = Some(Dialog::Shortcuts),
            Some("about") => return self.dialog = Some(Dialog::About),
            // The case that is open is under "Back to the case".
            Some("fluids") if self.new_case.is_none() => return self.perform(ctx, Cmd::New),
            Some("fluids") => return,
            Some("structures") => Mode::Structures,
            Some("heat") => Mode::Heat,
            Some("stress") => Mode::Stress,
            Some("solids") => Mode::Solids,
            Some("tools") => Mode::Tools,
            Some(id) => {
                let opened = self.start.suite.as_ref().and_then(|s| {
                    let at = s.found().apps.iter().position(|(app, _)| app.id == id)?;
                    Some(s.open(at))
                });
                if let Some(Err(message)) = opened {
                    self.notice = Some(message);
                }
                return;
            }
        };
        self.notice = None;
        if self.list_open() != Some(mode) {
            self.perform(ctx, mode.command());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn times_are_said_as_people_say_them() {
        let now = Local.with_ymd_and_hms(2026, 12, 31, 0, 30, 0).unwrap();
        let ago = |minutes: i64| when(u64::try_from(now.timestamp() - minutes * 60).unwrap(), now);
        assert_eq!(ago(20), "Today, 00:10");
        assert_eq!(ago(40), "Yesterday, 23:50");
        assert_eq!(ago(60 * 24 * 3), "2026-12-28");
        assert_eq!(when(u64::MAX, now), "");
    }

    #[test]
    fn the_greeting_follows_the_hour() {
        assert_eq!(
            [4, 5, 11, 12, 19, 20].map(greeting),
            [
                "Good evening",
                "Good morning",
                "Good morning",
                "Good afternoon",
                "Good afternoon",
                "Good evening"
            ]
        );
    }

    #[test]
    fn every_start_and_every_app_has_its_drawing() {
        for name in Mode::ALL
            .map(|m| m.entry().icon)
            .iter()
            .chain(&["module-draft"])
        {
            assert!(icons::suite::get(name).is_some(), "{name}");
        }
        for name in [
            "triangle",
            "temperature",
            "stretch",
            "cube",
            "mesh",
            "vectors",
        ] {
            assert!(icons::get(name).is_some(), "{name}");
        }
        let ctx = Context::default();
        for other in nodalia_suite::ENGINEERING
            .iter()
            .filter(|a| a.id != "vortia")
        {
            assert!(app_icon(&ctx, other.id).is_some(), "{}", other.name);
        }
    }
}
