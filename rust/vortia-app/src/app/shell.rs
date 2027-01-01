//! The window around a case, built from the engineering suite's shared parts
//! (`nodalia_theme::engineering`, specified in nodalia-design's `docs/suites/engineering.md`):
//! the title bar, a ribbon of workflow steps, the Browser with the case's tree, Properties,
//! the status bar with the run and its residuals, Home, and the command search.

use crate::i18n::{tr, trf};
use eframe::egui::{
    self, Color32, Context, Frame, Id, Key, Margin, Pos2, RichText, Sense, Vec2, ViewportCommand,
};
use nodalia_theme::engineering::{
    self as eng, Document, Look, TitleAction, TitleBar, TitleLabels, layout, menu,
};
use nodalia_theme::{Mode, Palette, for_egui, space, window_controls};
use std::path::{Path, PathBuf};

use super::newcase;
use super::workspace;
use super::{
    CaseView, Dialog, Screen, Tab, Tone, VortiaApp, grouped, muted, own_controls, palette,
    scientific, status_label, tone_colors,
};
use crate::residuals::{Residuals, Trouble};
use crate::summary::Summary;
use vortia_post::BalanceHistory;

/// Something the user asked for, from the File menu, the ribbon or the command search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cmd {
    New,
    Open,
    Tools,
    Run,
    Pause,
    Stop,
    CloseCase,
    Duplicate,
    Quit,
    Go(Tab),
    Show(Dialog),
    CheckUpdates,
    Structures,
    Heat,
    Stress,
    Solids,
    /// Another kind of study, as it was left.
    Mode(workspace::Mode),
    Assistant,
}

/// What the command search offers, in the order it lists them.
const COMMANDS: &[(&str, Cmd)] = &[
    ("Run the case", Cmd::Run),
    ("Pause or resume the run", Cmd::Pause),
    ("Stop the run", Cmd::Stop),
    ("New case", Cmd::New),
    ("Open a case", Cmd::Open),
    ("Engineering tools", Cmd::Tools),
    ("Structures", Cmd::Structures),
    ("Heat", Cmd::Heat),
    ("Stress", Cmd::Stress),
    ("Solids", Cmd::Solids),
    ("AI assistant", Cmd::Assistant),
    ("Close the case", Cmd::CloseCase),
    ("Duplicate the case", Cmd::Duplicate),
    ("Go to the geometry", Cmd::Go(Tab::Geometry)),
    ("Go to the mesh", Cmd::Go(Tab::Mesh)),
    ("Go to the run", Cmd::Go(Tab::Run)),
    ("Go to the results", Cmd::Go(Tab::Results)),
    ("Go to the boundary conditions", Cmd::Go(Tab::Conditions)),
    ("Go to the fluid", Cmd::Go(Tab::Fluid)),
    ("Go to the turbulence model", Cmd::Go(Tab::Turbulence)),
    ("Go to the viscosity", Cmd::Go(Tab::Transport)),
    ("Go to the run settings", Cmd::Go(Tab::Settings)),
    ("Go to the solver numbers", Cmd::Go(Tab::Numerics)),
    ("Go to the schemes", Cmd::Go(Tab::Schemes)),
    ("Preferences", Cmd::Show(Dialog::Preferences)),
    ("Keyboard shortcuts", Cmd::Show(Dialog::Shortcuts)),
    ("About Vortia", Cmd::Show(Dialog::About)),
    ("Check for updates…", Cmd::CheckUpdates),
    ("Report a problem", Cmd::Show(Dialog::Report)),
];

/// The studies that are not on screen, each as it was left.
#[derive(Default)]
pub(super) struct Shelf {
    structures: Option<crate::structures::Structures>,
    heat: Option<crate::heat::Heat>,
    stress: Option<crate::stress::Stress>,
    solids: Option<crate::solids::Solids>,
    tools: Option<crate::toolbox::Toolbox>,
}

/// What is picked on the picture or in its list.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) enum Selection {
    #[default]
    Nothing,
    Patch(String),
    /// The solid region of a conjugate heat transfer case.
    Solid,
}

pub(super) fn look_of(ctx: &Context) -> Look {
    Look::new(palette(ctx)).with_drafting()
}

impl VortiaApp {
    /// The whole window under the title bar: Home, or the case.
    pub(super) fn shell(&mut self, ui: &mut egui::Ui, ctx: &Context, maximized: bool) {
        let look = look_of(ctx);
        egui::Panel::top("vortia_title")
            .exact_size(layout::TITLE_BAR)
            .show_separator_line(false)
            .frame(Frame::NONE)
            .show(ui, |ui| self.title_bar(ui, ctx, &look, maximized));
        self.assistant_panel(ui, ctx, &look);
        if self.home || matches!(self.screen, Screen::Welcome) {
            self.home_page(ui, ctx, &look);
        } else {
            let command = match &mut self.screen {
                Screen::Case(case) => workspace::show(ui, ctx, &look, case),
                Screen::Welcome => None,
            };
            if let Some(command) = command {
                self.perform(ctx, command);
            }
        }
        self.search_dialog(ctx, &look);
    }

    /// Does what was asked for.
    pub(super) fn perform(&mut self, ctx: &Context, command: Cmd) {
        match command {
            Cmd::New => {
                self.home = true;
                self.notice = None;
                self.new_case = Some(newcase::NewCase::new(&newcase::NewCase::default_base()));
            }
            Cmd::Open => self.picker = Some(false),
            Cmd::Tools => self.show_tools(""),
            Cmd::Structures => self.show_structures(""),
            Cmd::Heat => self.show_heat(""),
            Cmd::Stress => self.show_stress(""),
            Cmd::Solids => self.show_solids(""),
            Cmd::Mode(mode) => self.change_mode(ctx, mode),
            Cmd::Assistant => self.toggle_assistant(),
            Cmd::Run => {
                self.start_run(ctx);
                if let Screen::Case(case) = &mut self.screen {
                    case.tab = Tab::Run;
                    self.home = false;
                }
            }
            Cmd::Pause => self.toggle_pause(),
            Cmd::Stop => self.stop_run(),
            Cmd::CloseCase => {
                self.close_case();
                self.home = matches!(self.screen, Screen::Welcome) || self.home;
            }
            Cmd::Duplicate => self.duplicate_case(),
            Cmd::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Cmd::Go(tab) => {
                if let Screen::Case(case) = &mut self.screen {
                    case.go(tab);
                    self.home = false;
                }
            }
            Cmd::Show(dialog) => self.dialog = Some(dialog),
            Cmd::CheckUpdates => self.updater.check_now(ctx),
        }
    }

    /// Goes to Home, and keeps the study on screen for when its kind is picked again.
    fn go_home(&mut self) {
        self.put_away();
        self.home = true;
    }

    /// Puts away the study of a module that is open, as it is.
    fn put_away(&mut self) {
        let shelf = &mut self.shelf;
        /// A list of studies, where nothing was started, never takes the place of a study.
        fn park<T>(from: &mut Option<T>, to: &mut Option<T>, is_list: impl Fn(&T) -> bool) {
            if let Some(page) = from.take()
                && (to.is_none() || !is_list(&page))
            {
                *to = Some(page);
            }
        }
        park(&mut self.structures, &mut shelf.structures, |s| s.start);
        park(&mut self.heat, &mut shelf.heat, |s| s.start);
        park(&mut self.stress, &mut shelf.stress, |s| s.start);
        park(&mut self.solids, &mut shelf.solids, |s| s.start);
        park(&mut self.tools, &mut shelf.tools, |_| false);
        self.new_case = None;
        self.stl = None;
        self.notice = None;
    }

    /// Goes to another kind of study, and keeps the one on screen as it is.
    fn change_mode(&mut self, ctx: &Context, mode: workspace::Mode) {
        use workspace::Mode;
        self.put_away();
        let shelf = &mut self.shelf;
        self.home = true;
        match mode {
            Mode::Fluids if matches!(self.screen, Screen::Case(_)) => self.home = false,
            Mode::Fluids => self.perform(ctx, Cmd::New),
            Mode::Structures => match shelf.structures.take() {
                kept @ Some(_) => self.structures = kept,
                None => self.show_structures(""),
            },
            Mode::Heat => match shelf.heat.take() {
                kept @ Some(_) => self.heat = kept,
                None => self.show_heat(""),
            },
            Mode::Stress => match shelf.stress.take() {
                kept @ Some(_) => self.stress = kept,
                None => self.show_stress(""),
            },
            Mode::Solids => match shelf.solids.take() {
                kept @ Some(_) => self.solids = kept,
                None => self.show_solids(""),
            },
            Mode::Tools => match shelf.tools.take() {
                kept @ Some(_) => self.tools = kept,
                None => self.show_tools(""),
            },
        }
    }

    // --- Title bar ---------------------------------------------------------------------------

    fn title_bar(&mut self, ui: &mut egui::Ui, ctx: &Context, look: &Look, maximized: bool) {
        let name = match &self.screen {
            Screen::Case(case) => Some(case.name()),
            Screen::Welcome => None,
        };
        let documents: Vec<Document> = name
            .iter()
            .map(|name| Document {
                name,
                modified: false,
            })
            .collect();
        // Nodalia's controls lead the bar when the desktop keeps its buttons at the left, and end
        // it otherwise.
        let side = if nodalia_caption::WANTED {
            nodalia_theme::titlebar::Side::Right
        } else {
            nodalia_theme::titlebar::system_side()
        };
        let controls_left = own_controls() && side == nodalia_theme::titlebar::Side::Left;
        let controls_room = if nodalia_caption::WANTED {
            nodalia_caption::WIDTH
        } else if own_controls() {
            window_controls::WIDTH + space::SM
        } else {
            0.0
        };
        let controls_width = if controls_left { 0.0 } else { controls_room };
        // macOS: the window's content runs under its title bar, so the system's traffic lights sit
        // over the left end of this bar and the bar keeps that room free. They are gone in full
        // screen. The bar's own content starts 8 points in, which is part of the room.
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let lights_room = if fullscreen {
            0.0
        } else {
            super::lights_room()
        };
        let icon = mark(ctx, 24.0).map(|icon| icon.id());
        let bar = TitleBar {
            app: "Vortia",
            icon,
            documents: &documents,
            active: (!self.home && !documents.is_empty()).then_some(0),
            labels: TitleLabels {
                home: tr("Home"),
                file: tr("File"),
                save: tr("Save"),
                undo: tr("Undo"),
                redo: tr("Redo"),
                new_document: tr("Open a case"),
                close_document: tr("Close the case"),
                search: tr("Search commands"),
                menu: tr("Menu"),
            },
            quick_access: &[],
            controls_width,
            leading_width: if controls_left {
                controls_room
            } else {
                lights_room
            },
        };
        let drag = |ui: &mut egui::Ui, rect| {
            let id = ui.scope_id().with("vortia_title_drag");
            ui.interact(rect, id, egui::Sense::click_and_drag())
        };
        let out = eng::title_bar_trailing(ui, look, &bar, drag, |ui| {
            self.assistant_button(ui, look);
        });
        if own_controls() || super::lights_in_bar() {
            if out.drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            if out.drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            }
        }
        if nodalia_caption::WANTED {
            let labels = nodalia_caption::Labels {
                minimize: tr("Minimize"),
                maximize: tr("Maximize"),
                restore: tr("Restore"),
                close: tr("Close"),
            };
            if let Some(command) = nodalia_caption::show(ui, out.controls, labels) {
                ctx.send_viewport_cmd(command);
            }
        } else if own_controls() {
            let focused = ctx.input(|i| i.focused);
            let mode = if ctx.global_style().visuals.dark_mode {
                Mode::Dark
            } else {
                Mode::Light
            };
            let labels = window_controls::Labels {
                minimize: tr("Minimize"),
                maximize: tr("Maximize"),
                restore: tr("Restore"),
                close: tr("Close"),
            };
            // The buttons keep NDL's margin from the window's edge, whichever end they are at.
            let bar = ui.max_rect();
            let controls = nodalia_theme::titlebar::Placement::nodalia(side).controls_rect(
                egui::Rect::from_min_max(
                    Pos2::new(bar.left(), out.controls.top()),
                    Pos2::new(bar.right(), out.controls.bottom()),
                ),
            );
            let action = window_controls::show_on(
                ui,
                controls,
                side,
                &look.palette,
                mode,
                focused,
                maximized,
                labels,
            );
            if let Some(action) = action {
                ctx.send_viewport_cmd(match action {
                    window_controls::Action::Minimize => ViewportCommand::Minimized(true),
                    window_controls::Action::Maximize => ViewportCommand::Maximized(true),
                    window_controls::Action::Restore => ViewportCommand::Maximized(false),
                    window_controls::Action::Close => ViewportCommand::Close,
                });
            }
        }
        let bottom = ui.min_rect().bottom();
        let at = |x: f32| Pos2::new(x, bottom - 4.0);
        let pointer_x = ctx.pointer_interact_pos().map(|p| p.x);
        match out.action {
            Some(TitleAction::Home) => self.go_home(),
            Some(TitleAction::File) => {
                let x = pointer_x.map_or(0.0, |x| x - 20.0);
                ctx.data_mut(|d| d.insert_temp(file_menu().with("at"), at(x)));
                egui::Popup::toggle_id(ctx, file_menu());
            }
            Some(TitleAction::Menu) => {
                let x = pointer_x.unwrap_or(0.0);
                ctx.data_mut(|d| d.insert_temp(app_menu().with("at"), at(x)));
                egui::Popup::toggle_id(ctx, app_menu());
            }
            // Vortia's editors save themselves (each has its own Save), and there is no
            // document-wide history.
            Some(TitleAction::Save | TitleAction::Undo | TitleAction::Redo) => {}
            Some(TitleAction::Document(_)) => self.home = false,
            Some(TitleAction::CloseDocument(_)) => self.perform(ctx, Cmd::CloseCase),
            Some(TitleAction::NewDocument) => self.perform(ctx, Cmd::Open),
            Some(TitleAction::Search) => self.search = Some(String::new()),
            None => {}
        }
        self.title_menus(ui, ctx, look);
    }

    /// The File menu and the app's menu, opened from the title bar. Both are the suite's menu
    /// (`engineering::menu`), the same surface Torno and Forja open from the same buttons.
    fn title_menus(&mut self, ui: &egui::Ui, ctx: &Context, look: &Look) {
        let mut chosen = None;
        let mut recent: Option<PathBuf> = None;
        let at = |id: Id| {
            ctx.data(|d| d.get_temp::<Pos2>(id.with("at")))
                .unwrap_or_default()
        };
        let case_open = matches!(self.screen, Screen::Case(_));
        let running = matches!(&self.screen, Screen::Case(case) if case.running());
        let popup = |id: Id| {
            menu::popup(
                egui::Popup::new(id, ctx.clone(), at(id), ui.layer_id())
                    .kind(egui::PopupKind::Menu)
                    .open_memory(None),
                look,
            )
        };
        popup(file_menu()).show(|ui| {
            ui.set_min_width(menu::metric::MIN_WIDTH);
            let mut item = |ui: &mut egui::Ui, row: menu::Item, command: Cmd| {
                if menu::item(ui, look, &row).clicked() {
                    chosen = Some(command);
                    ui.close();
                }
            };
            item(ui, menu::Item::new(tr("New case")).icon("file"), Cmd::New);
            item(
                ui,
                menu::Item::new(tr("Open a case")).icon("folder"),
                Cmd::Open,
            );
            menu::submenu(
                ui,
                look,
                &menu::Item::new(tr("Open recent"))
                    .icon("history")
                    .enabled(!self.prefs.recent.is_empty()),
                |ui| {
                    for dir in &self.prefs.recent {
                        let name = dir.file_name().map_or_else(
                            || dir.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        if menu::item(ui, look, &menu::Item::new(&name))
                            .on_hover_text(dir.display().to_string())
                            .clicked()
                        {
                            recent = Some(dir.clone());
                            ui.close();
                        }
                    }
                },
            );
            menu::separator(ui, look);
            item(
                ui,
                menu::Item::new(tr("Run"))
                    .icon("play")
                    .enabled(case_open && !running),
                Cmd::Run,
            );
            item(
                ui,
                menu::Item::new(tr("Pause or resume"))
                    .icon("pause")
                    .enabled(running),
                Cmd::Pause,
            );
            item(
                ui,
                menu::Item::new(tr("Stop")).icon("stop").enabled(running),
                Cmd::Stop,
            );
            menu::separator(ui, look);
            item(
                ui,
                menu::Item::new(tr("Duplicate the case"))
                    .icon("copy")
                    .enabled(case_open && !running),
                Cmd::Duplicate,
            );
            item(
                ui,
                menu::Item::new(tr("Close the case"))
                    .icon("close")
                    .enabled(case_open && !running),
                Cmd::CloseCase,
            );
            menu::separator(ui, look);
            item(ui, menu::Item::new(tr("Quit")).icon("log-out"), Cmd::Quit);
        });
        popup(app_menu()).show(|ui| {
            ui.set_min_width(menu::metric::MIN_WIDTH);
            for (label, icon, command) in [
                (
                    tr("Preferences"),
                    "settings",
                    Cmd::Show(Dialog::Preferences),
                ),
                (
                    tr("Keyboard shortcuts"),
                    "keyboard",
                    Cmd::Show(Dialog::Shortcuts),
                ),
                (tr("Report a problem"), "flag", Cmd::Show(Dialog::Report)),
                (tr("Check for updates…"), "refresh", Cmd::CheckUpdates),
                (tr("About Vortia"), "info", Cmd::Show(Dialog::About)),
            ] {
                if menu::item(ui, look, &menu::Item::new(label).icon(icon)).clicked() {
                    chosen = Some(command);
                    ui.close();
                }
            }
        });
        if let Some(command) = chosen {
            self.perform(ctx, command);
        }
        if let Some(dir) = recent
            && let Err(message) = self.open_case(&dir)
        {
            self.notice = Some(message);
        }
    }

    // --- Command search ----------------------------------------------------------------------

    fn search_dialog(&mut self, ctx: &Context, look: &Look) {
        let Some(query) = self.search.as_mut() else {
            return;
        };
        let p = &look.palette;
        let needle = query.trim().to_lowercase();
        let hits: Vec<&(&str, Cmd)> = COMMANDS
            .iter()
            .filter(|(label, _)| needle.is_empty() || tr(label).to_lowercase().contains(&needle))
            .collect();
        // The arrows move through the matches and Enter runs the one that is marked.
        let id = Id::NULL.with("command-search");
        let mut marked = ctx
            .data(|d| d.get_temp::<usize>(id.with("marked")))
            .unwrap_or(0);
        let (up, down, enter) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::Enter),
            )
        });
        if down {
            marked += 1;
        } else if up {
            marked = marked.saturating_sub(1);
        }
        marked = marked.min(hits.len().saturating_sub(1));
        let mut chosen = hits
            .get(marked)
            .filter(|_| enter)
            .map(|(_, command)| *command);
        let area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 96.0))
            .order(egui::Order::Foreground);
        let modal = egui::Modal::new(id)
            .area(area)
            .frame(super::dialog_frame(ctx));
        let response = modal.show(ctx, |ui| {
            let screen = ctx.content_rect().size();
            ui.set_width(560.0_f32.min(screen.x - 40.0));
            let field = ui.add(
                egui::TextEdit::singleline(query)
                    .frame(crate::app::field(ui))
                    .hint_text(tr("Search commands"))
                    .desired_width(f32::INFINITY),
            );
            field.request_focus();
            if field.changed() {
                marked = 0;
            }
            ui.add_space(space::SM);
            if hits.is_empty() {
                ui.label(RichText::new(tr("Nothing matches.")).color(muted(p)));
            }
            egui::ScrollArea::vertical()
                .max_height(360.0_f32.min(screen.y - 220.0).max(120.0))
                .id_salt("command-search-list")
                .show(ui, |ui| {
                    for (i, (label, command)) in hits.iter().enumerate() {
                        let (rect, row) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 28.0),
                            egui::Sense::click(),
                        );
                        if i == marked || row.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                eng::layout::ROW_RADIUS,
                                for_egui::color(p.accent_subtle),
                            );
                        }
                        let ink = if i == marked {
                            p.accent_text
                        } else {
                            p.text_primary
                        };
                        ui.painter().text(
                            rect.left_center() + egui::vec2(10.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            tr(label),
                            eng::body(),
                            for_egui::color(ink),
                        );
                        row.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, tr(label))
                        });
                        if i == marked && (up || down) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            chosen = Some(*command);
                        }
                    }
                });
        });
        let close = response.should_close();
        ctx.data_mut(|d| d.insert_temp(id.with("marked"), marked));
        if chosen.is_some() || close {
            ctx.data_mut(|d| d.remove::<usize>(id.with("marked")));
            self.search = None;
        }
        if let Some(command) = chosen {
            self.perform(ctx, command);
        }
    }
}

fn file_menu() -> Id {
    Id::NULL.with("vortia_file_menu")
}

fn app_menu() -> Id {
    Id::NULL.with("vortia_app_menu")
}

pub(super) fn case_properties(ui: &mut egui::Ui, look: &Look, s: &Summary) {
    let p = &look.palette;
    ui.scope(|ui| {
        let row = |ui: &mut egui::Ui, name: &str, text: String| {
            workspace::figure(ui, look, name, &text);
        };
        if let Some(app) = &s.application {
            row(ui, tr("Solver"), app.clone());
        }
        if let (Some(start), Some(end)) = (s.start_time, s.end_time) {
            row(ui, tr("Time"), trf("{} to {} s", &[&start, &end]));
        }
        if let Some(dt) = s.delta_t {
            row(ui, tr("Time step"), format!("{dt} s"));
        }
        if let Some(every) = s.write_interval {
            row(ui, tr("Writes every"), every.to_string());
        }
        if let Some(Ok(mesh)) = &s.mesh {
            row(ui, tr("Cells"), grouped(mesh.cells));
            row(ui, tr("Faces"), grouped(mesh.faces));
            row(ui, tr("Points"), grouped(mesh.points));
            row(ui, tr("Patches"), mesh.patches.len().to_string());
        }
        if let Some(last) = s.times.last() {
            row(ui, tr("Written up to"), format!("{last} s"));
        }
    });
    match &s.mesh {
        None => {
            ui.add_space(space::SM);
            ui.label(RichText::new(tr("The case has no mesh yet.")).color(muted(p)));
        }
        Some(Err(message)) => {
            ui.add_space(space::SM);
            ui.colored_label(for_egui::color(p.status_danger_fg), message);
        }
        Some(Ok(_)) => {}
    }
}

pub(super) fn solid_properties(ui: &mut egui::Ui, look: &Look, s: &Summary) {
    let Some(solid) = &s.solid else {
        ui.label(RichText::new(tr("The case has no solid.")).color(muted(&look.palette)));
        return;
    };
    let row = |ui: &mut egui::Ui, name: &str, text: String| {
        workspace::figure(ui, look, name, &text);
    };
    ui.scope(|ui| {
        row(ui, tr("Cells"), grouped(solid.cells));
        row(
            ui,
            tr("Conductivity"),
            format!("{} W/mK", scientific(Some(solid.conductivity))),
        );
        row(
            ui,
            tr("Heat generated"),
            format!("{} W/m³", scientific(Some(solid.generation))),
        );
    });
    let Some(report) = &solid.report else {
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr("Run the case to see the solid's temperatures."))
                .font(eng::caption())
                .color(muted(&look.palette)),
        );
        return;
    };
    ui.add_space(space::SM);
    ui.scope(|ui| {
        row(ui, tr("Hottest"), format!("{:.2} K", report.t_max));
        row(ui, tr("Mean"), format!("{:.2} K", report.t_mean));
        row(ui, tr("Coldest"), format!("{:.2} K", report.t_min));
        row(
            ui,
            tr("Heat generated"),
            format!("{} W", scientific(Some(report.generated))),
        );
        row(
            ui,
            tr("Heat out"),
            format!("{} W", scientific(Some(report.heat_out))),
        );
        row(ui, tr("Wall"), format!("{:.2} K", report.wall_mean));
    });
}

pub(super) fn patch_properties(ui: &mut egui::Ui, look: &Look, s: &Summary, name: &str) {
    let patch = s
        .mesh
        .as_ref()
        .and_then(|m| m.as_ref().ok())
        .and_then(|m| m.patches.iter().find(|p| p.name == name));
    let Some(patch) = patch else {
        ui.label(RichText::new(tr("This patch is not in the mesh.")).color(muted(&look.palette)));
        return;
    };
    ui.scope(|ui| {
        workspace::figure(ui, look, tr("Type"), &patch.kind);
        workspace::figure(ui, look, tr("Faces"), &grouped(patch.faces));
    });
    if patch.kind == "wall" {
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr(tr(
                "Shear, y+, forces and heat flux of this wall are under Results.",
            )))
            .font(eng::caption())
            .color(muted(&look.palette)),
        );
    }
}

/// The warning for a run whose residuals are going the wrong way, and what to try.
fn trouble_message(trouble: &Trouble) -> String {
    match trouble {
        Trouble::NotANumber { field, step } => format!(
            "The residual of {field} is not a number at step {step}: the fields are no longer \
             valid. Stop the run and check the boundary conditions, the initial values and the \
             mesh; lower the relaxation factors in Numerics before running again."
        ),
        Trouble::Growing {
            field,
            step,
            residual,
            lowest,
        } => format!(
            "The residual of {field} has risen to {residual:.3e} at step {step} from a lowest \
             value of {lowest:.1e}: the run seems to diverge. Stop it and check the boundary \
             conditions and the mesh; lower the relaxation factors in Numerics before running \
             again."
        ),
    }
}

/// What the residuals warn of, and the button that keeps them as a table.
pub(super) fn residual_notes(ui: &mut egui::Ui, p: &Palette, residuals: &Residuals, case: &Path) {
    if residuals.is_empty() {
        return;
    }
    if let Some(trouble) = residuals.trouble() {
        ui.colored_label(
            for_egui::color(p.status_danger_fg),
            trouble_message(&trouble),
        );
    }
    let note_id = egui::Id::unique(("residuals-saved", case));
    if ui.button(tr("Save the residuals as CSV")).clicked() {
        let relative = Path::new("postProcessing")
            .join("residuals")
            .join("residuals.csv");
        let note =
            match vortia_foamfile::write::atomic(&case.join(&relative), residuals.csv().as_bytes())
            {
                Ok(()) => (true, trf("Saved to {}.", &[&relative.display()])),
                Err(e) => (false, e.to_string()),
            };
        ui.data_mut(|d| d.insert_temp(note_id, note));
    }
    if let Some((ok, message)) = ui.data(|d| d.get_temp::<(bool, String)>(note_id)) {
        let tone = if ok {
            p.status_success_fg
        } else {
            p.status_danger_fg
        };
        ui.colored_label(for_egui::color(tone), message);
    }
    ui.add_space(space::MD);
}

/// What entered against what left, from the flux the run wrote: a case that conserves mass
/// closes this to a small fraction of a percent once it has converged.
pub(super) fn balance_card(ui: &mut egui::Ui, p: &Palette, balance: Option<&BalanceHistory>) {
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(tr("Mass balance")).strong());
        let Some(b) = balance else {
            ui.label(
                RichText::new(tr("It appears once a run has written the flux (phi)."))
                    .color(muted(p)),
            );
            return;
        };
        ui.label(
            RichText::new(trf(
                "Times {} to {} ({} written): mean {} %, worst {} %",
                &[
                    &b.first,
                    &b.last,
                    &b.samples,
                    &format!("{:.3}", b.mean_abs_percent),
                    &format!("{:.3}", b.max_abs_percent),
                ],
            ))
            .color(muted(p)),
        );
        ui.add_space(space::SM);
        egui::Grid::new("balance")
            .num_columns(2)
            .spacing([space::XL, space::XS])
            .show(ui, |ui| {
                for (patch, flux) in &b.latest.patches {
                    ui.label(RichText::new(patch).color(muted(p)));
                    ui.label(RichText::new(format!("{flux:+.4e}")).monospace());
                    ui.end_row();
                }
                ui.label(RichText::new(tr("Net")).strong());
                ui.label(
                    RichText::new(format!(
                        "{:+.4e} ({:+.3} %)",
                        b.latest.net(),
                        b.latest.percent()
                    ))
                    .monospace(),
                );
                ui.end_row();
            });
    });
}

/// What has to be saved before the case runs.
pub(super) fn pending_edits(ui: &mut egui::Ui, p: &Palette, case: &CaseView) {
    if !case.pending_edits() {
        return;
    }
    ui.colored_label(
        for_egui::color(p.status_danger_fg),
        tr("Save or revert your edits before running, or duplicate the case to run a new copy."),
    );
    if let Some(field) = case.edited_field() {
        ui.label(format!("{}/{}", case.start_time(), field.field));
    }
    for (file, _) in case.edited_files() {
        ui.label(format!("{}/{}", file.folder(), file.name()));
    }
    if case.edited_settings().is_some() {
        ui.label("system/controlDict");
    }
    ui.add_space(space::MD);
}

/// What the solver says as it goes.
pub(super) fn run_log(ui: &mut egui::Ui, p: &Palette, case: &CaseView) {
    ui.label(RichText::new(tr("Log")).color(muted(p)));
    Frame::NONE
        .fill(for_egui::color(p.surface_sunken))
        .corner_radius(super::corner(nodalia_theme::component::CONTROL_RADIUS))
        .inner_margin(Margin::same(space::MD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(if case.log.is_empty() { 40.0 } else { 240.0 });
            egui::ScrollArea::vertical()
                .id_salt("run-log")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if case.log.is_empty() {
                        ui.label(
                            RichText::new(tr("The solver's output appears here.")).color(muted(p)),
                        );
                    }
                    for line in &case.log {
                        ui.label(RichText::new(line).font(eng::value_font()));
                    }
                });
        });
}

// --- Status bar ------------------------------------------------------------------------------

/// What the run is doing, in a word and a tone.
pub(super) fn run_state(case: &CaseView) -> (String, Tone) {
    use crate::session::Outcome;
    if case.running() {
        let paused = case.session.as_ref().is_some_and(|s| s.is_paused());
        let text = match (&case.report, case.stopping) {
            (_, true) => tr("Stopping").to_owned(),
            _ if paused => tr("Paused").to_owned(),
            (Some(report), false) => trf("Running · {}", &[&status_label(&report.status).0]),
            (None, false) => tr("Running").to_owned(),
        };
        return (text, Tone::Info);
    }
    match &case.outcome {
        Some(Outcome::Done) => (tr("Finished").into(), Tone::Success),
        Some(Outcome::Stopped) => (tr("Stopped").into(), Tone::Warning),
        Some(Outcome::Failed(_)) => (tr("Failed").into(), Tone::Danger),
        None => (tr("Ready").into(), Tone::Info),
    }
}

/// The run and its numbers, with `end` at the far right.
pub(super) fn status_bar(
    ui: &mut egui::Ui,
    look: &Look,
    case: &CaseView,
    end: &mut dyn FnMut(&mut egui::Ui),
) {
    let p = &look.palette;
    let (state, tone) = run_state(case);
    let dot: Color32 = tone_colors(p, tone).0;
    eng::status_bar(
        ui,
        |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, dot);
            ui.label(RichText::new(state).color(for_egui::color(p.text_primary)));
            if let Some(app) = &case.application {
                ui.label(RichText::new(format!("·  {app}")).color(muted(p)));
            }
        },
        |ui| {
            end(ui);
            let Some(report) = &case.report else {
                return;
            };
            // Drawn from the right edge, so the last value is the first one drawn.
            eng::status_value(
                ui,
                look,
                &format!("change {}", scientific(report.field_change)),
            );
            eng::status_value(
                ui,
                look,
                &format!("equations {}", scientific(report.equation_error)),
            );
            eng::status_value(
                ui,
                look,
                &format!("mass {}", scientific(report.global_mass)),
            );
            if let Some(time) = report.time {
                eng::status_value(ui, look, &format!("t {time}"));
            }
        },
    );
}

impl CaseView {
    /// Opens a view, and forgets the patch that was picked where there is none to pick.
    pub(super) fn go(&mut self, tab: Tab) {
        use workspace::Step;
        if !matches!(Step::of(tab), Step::Geometry | Step::Mesh | Step::Physics) {
            self.selection = Selection::Nothing;
        }
        self.tab = tab;
    }
}

/// The app's icon, in the drawing the person chose in Preferences (La cara until they do). The
/// macOS and Windows bundles carry the official one in `assets/app-icon`.
pub fn app_icon() -> nodalia_app_icon::Chooser {
    let folder = crate::prefs::default_file().and_then(|file| file.parent().map(PathBuf::from));
    nodalia_app_icon::Chooser::load(&nodalia_app_icon::apps::VORTIA, folder)
}

/// The app's official icon at `points`, drawn at that size so it stays sharp; made once per size.
pub(super) fn mark(ctx: &Context, points: f32) -> Option<egui::TextureHandle> {
    nodalia_app_icon::texture(
        ctx,
        &nodalia_app_icon::apps::VORTIA,
        nodalia_app_icon::Style::Face,
        points,
    )
}

/// What the geometry panel says about a surface, as sentences.
pub(super) fn stl_lines(s: &vortia_mesh::stl::Summary) -> Vec<String> {
    let mut lines = vec![
        trf(
            "{} triangles, {} vertices",
            &[&grouped(s.triangles), &grouped(s.vertices)],
        ),
        trf(
            "Size {} × {} × {}",
            &[
                &g4(s.high[0] - s.low[0]),
                &g4(s.high[1] - s.low[1]),
                &g4(s.high[2] - s.low[2]),
            ],
        ),
        trf("Area {}", &[&g4(s.area)]),
    ];
    lines.push(match s.volume {
        Some(v) => trf("Closed solid, volume {}", &[&g4(v)]),
        None => trf(
            "Not closed: {} open edges, {} edges shared by more than two triangles",
            &[&grouped(s.open_edges), &grouped(s.non_manifold_edges)],
        ),
    });
    if s.degenerate > 0 {
        lines.push(trf("{} triangles have no area", &[&grouped(s.degenerate)]));
    }
    lines
}

/// Four significant figures, in the units of the file (an STL has none).
fn g4(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".to_owned();
    }
    let digits = 3 - v.abs().log10().floor() as i32;
    let decimals = digits.clamp(0, 9) as usize;
    if v.abs() >= 1e6 || v.abs() < 1e-3 {
        format!("{v:.3e}")
    } else {
        format!("{v:.decimals$}")
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::convergence::Convergence;
    use crate::prefs::Prefs;

    fn case_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("system")).unwrap();
        std::fs::write(
            dir.path().join("system/controlDict"),
            "FoamFile { version 2.0; format ascii; class dictionary; object controlDict; }\n\
             application vortiaCentralFoam;\n",
        )
        .unwrap();
        dir
    }

    fn app_with(case: &std::path::Path) -> VortiaApp {
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        app.open_case(case).unwrap();
        app
    }

    fn frame(app: &mut VortiaApp, ctx: &Context) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui));
        output.textures_delta.clear();
    }

    /// The close button keeps NDL's 8 points from the window's edge, as in the rest of the suite.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_close_button_stands_clear_of_the_windows_edge() {
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        let ctx = Context::default();
        let size = egui::vec2(1200.0, 800.0);
        let mut commands = Vec::new();
        // The left end of the button when it ends 8 points in: 36 to 8 points from the edge.
        let pos = egui::pos2(size.x - 34.0, layout::TITLE_BAR / 2.0);
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for event in [
            egui::Event::PointerMoved(pos),
            egui::Event::PointerMoved(pos),
            press(true),
            press(false),
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: vec![event],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.ui(ui));
            output.textures_delta.clear();
            commands.extend(
                output
                    .viewport_output
                    .into_values()
                    .flat_map(|v| v.commands),
            );
        }
        assert!(commands.contains(&ViewportCommand::Close), "{commands:?}");
    }

    #[test]
    fn the_residual_chart_draws_every_shape_of_history() {
        let ctx = Context::default();
        let look = look_of(&ctx);
        let mut view = eng::chart::ChartView::default();
        // Nothing yet, one step, a flat run, a long run and a residual that is not a number.
        let histories: [&[&str]; 5] = [
            &[],
            &[
                "smoothSolver:  Solving for Ux, Initial residual = 1e-1, Final residual = 1e-5, No Iterations 1",
            ],
            &[
                "Solving for p, Initial residual = 1e-3, Final residual = 1e-6, No Iterations 2",
                "Solving for p, Initial residual = 1e-3, Final residual = 1e-6, No Iterations 2",
            ],
            &[],
            &["Solving for Ux, Initial residual = nan, Final residual = 1, No Iterations 1"],
        ];
        for (n, lines) in histories.iter().enumerate() {
            let mut residuals = Residuals::default();
            if n == 3 {
                for i in 0..5000 {
                    residuals.push(&format!(
                        "Solving for Ux, Initial residual = {:e}, Final residual = 1e-6, No Iterations 1",
                        1.0 / f64::from(i + 1)
                    ));
                }
            }
            for line in *lines {
                residuals.push(line);
            }
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::super::workspace::residual_chart(ui, &look, &residuals, &mut view);
            });
            output.textures_delta.clear();
        }
    }

    fn view(app: &mut VortiaApp) -> &mut CaseView {
        match &mut app.screen {
            Screen::Case(case) => case,
            Screen::Welcome => panic!("the test opened a case"),
        }
    }

    #[test]
    fn a_picked_patch_is_forgotten_where_there_is_none_to_see() {
        let dir = case_dir();
        let mut app = app_with(dir.path());
        let case = view(&mut app);
        case.go(Tab::Mesh);
        case.selection = Selection::Patch("inlet".into());
        case.go(Tab::Mesh);
        assert_eq!(case.selection, Selection::Patch("inlet".into()));
        case.go(Tab::Schemes);
        assert_eq!(case.selection, Selection::Nothing);
    }

    #[test]
    fn commands_move_between_home_the_views_and_the_dialogs() {
        let dir = case_dir();
        let ctx = Context::default();
        let mut app = app_with(dir.path());
        assert!(!app.home);
        app.perform(&ctx, Cmd::Open);
        assert_eq!(app.picker.take(), Some(false));
        app.accept_selection(&ctx, Ok(None));
        assert!(!app.home);
        app.accept_selection(&ctx, Ok(Some(dir.path().join("system/controlDict"))));
        assert!(!app.home && app.notice.is_none());
        app.perform(&ctx, Cmd::Go(Tab::Schemes));
        assert!(!app.home);
        assert_eq!(view(&mut app).tab, Tab::Schemes);
        app.perform(&ctx, Cmd::Show(Dialog::About));
        assert_eq!(app.dialog, Some(Dialog::About));
        app.perform(&ctx, Cmd::CloseCase);
        assert!(matches!(app.screen, Screen::Welcome));
        // With no case open, a view cannot be gone to.
        app.perform(&ctx, Cmd::Go(Tab::Mesh));
        assert!(matches!(app.screen, Screen::Welcome));
    }

    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    fn drop_on(app: &mut VortiaApp, ctx: &Context, path: &std::path::Path) {
        let mut input = egui::RawInput::default();
        input
            .dropped_files
            .push(std::sync::Arc::new(Dropped(path.to_path_buf())));
        let mut output = ctx.run_ui(input, |ui| app.ui(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn edit_solve_and_reopen_a_workbench_mesh() {
        use std::time::{Duration, Instant};
        use vortia_core::{Aabb, Vec3};
        use vortia_mesh::{blocks, fluent_write};

        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("Box.wbpj");
        let folder = root.path().join("Box_files/dp0");
        std::fs::create_dir_all(&folder).unwrap();
        let mut mesh = blocks::structured_box_raw(
            Aabb {
                min: Vec3::new(0.0, 0.0, 0.0),
                max: Vec3::new(2.0, 1.0, 1.0),
            },
            [4, 2, 2],
        )
        .unwrap();
        for patch in &mut mesh.patches {
            if patch.name == "xMin" || patch.name == "xMax" {
                patch.kind = "patch".into();
                patch.name = if patch.name == "xMin" {
                    "inlet"
                } else {
                    "outlet"
                }
                .into();
            }
        }
        let msh = fluent_write::foam_to_fluent(&mesh, &Default::default()).unwrap();
        std::fs::write(folder.join("Box.msh"), &msh.text).unwrap();
        let xml = r#"<Storage><Object Name="/FileContainer/FileReference:F1"><member-data valType="String">{"DisplayText": "Box.msh", "Location": "Box_files/dp0/Box.msh"}</member-data></Object></Storage>"#;
        std::fs::write(&file, xml).unwrap();
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        drop_on(&mut app, &ctx, &file);
        let deadline = Instant::now() + Duration::from_secs(30);
        let wait = || {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        let view = app.stl.as_mut().unwrap();
        while view.reading() {
            view.poll();
            wait();
        }
        assert!(view.loaded().is_some(), "{:?}", view.failure());
        let draw = |app: &mut VortiaApp, events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.ui(ui));
            output.textures_delta.clear();
            output
        };
        for label in [
            tr("Create editable case"),
            tr("Set unassigned flow boundaries to walls"),
            tr("Create case"),
        ] {
            frame(&mut app, &ctx);
            let output = draw(&mut app, vec![]);
            if label == tr("Set unassigned flow boundaries to walls") {
                assert!(!file.with_extension("vortia").exists());
            }
            let pos = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            });
            assert!(pos.is_some(), "missing button {label}");
            let pos = pos.unwrap();
            for pressed in [true, false] {
                let click = egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                let _ = draw(&mut app, vec![egui::Event::PointerMoved(pos), click]);
            }
        }
        while !matches!(app.screen, Screen::Case(_)) {
            frame(&mut app, &ctx);
            wait();
        }
        let dir = file.with_extension("vortia");
        assert!(matches!(&app.screen, Screen::Case(c) if c.tab == Tab::Conditions));
        let report = std::fs::read_to_string(dir.join("import.txt")).unwrap();
        assert_eq!(report.matches("\tpatch\twall\t").count(), 4);
        let control = dir.join("system/controlDict");
        let settings = std::fs::read_to_string(&control).unwrap();
        let short = settings.replace("2000;", "3;").replace("100;", "1;");
        std::fs::write(control, short).unwrap();
        app.start_run(&ctx);
        if let Screen::Case(case) = &mut app.screen {
            while case.session.is_some() {
                case.poll();
                wait();
            }
            assert!(matches!(case.outcome, Some(crate::session::Outcome::Done)));
        }
        assert!(dir.join("1/U").is_file() && dir.join("1/p").is_file());
        assert_eq!(std::fs::read_to_string(file).unwrap(), xml);
        assert_eq!(
            std::fs::read_to_string(folder.join("Box.msh")).unwrap(),
            msh.text
        );
        let mut reopened = app_with(&dir);
        frame(&mut reopened, &ctx);
        assert!(matches!(reopened.screen, Screen::Case(_)));
    }

    #[test]
    fn dropping_a_case_folder_opens_it_as_a_case() {
        let dir = case_dir();
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        assert!(matches!(app.screen, Screen::Welcome));
        drop_on(&mut app, &ctx, dir.path());
        assert!(matches!(app.screen, Screen::Case(_)) && !app.home);
    }

    #[test]
    fn dropping_a_geometry_file_shows_it_on_home() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wall.obj");
        std::fs::write(
            &file,
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n",
        )
        .unwrap();
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        drop_on(&mut app, &ctx, &file);
        assert!(app.home && app.stl.is_some());
        assert!(app.notice.is_none());
    }

    #[test]
    fn workbench_preview_keeps_partial_projects_browsable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Study.wbpj");
        let mut xml = String::from("<Storage>");
        for n in 0..7 {
            xml.push_str(&format!(r#"<Object Name="/FileContainer/FileReference:F{n}"><member-data valType="String">{{"DisplayText": "hex.cas.h5", "Location": "Study_files/dp{n}/hex.cas.h5"}}</member-data></Object>"#));
        }
        std::fs::write(&file, xml + "</Storage>").unwrap();
        let folder = dir.path().join("Study_files/dp3");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests/cff/hex.cas.h5"),
            folder.join("hex.cas.h5"),
        )
        .unwrap();
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        drop_on(&mut app, &ctx, &file);
        let view = app.stl.as_mut().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while view.reading() {
            assert!(std::time::Instant::now() < deadline);
            view.poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let index = view.project.as_ref().unwrap();
        assert_eq!((index.selected, index.missing), (Some(3), 6));
        assert_ne!(index.entries[0].1, index.entries[3].1);
        view.select(0, || {});
        assert!(view.loaded().is_some());
        for width in [340.0, 960.0] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(width);
                let look = look_of(&ctx);
                assert!(super::super::geometry_page::page(ui, &look, view, false, None).is_none());
            });
            output.textures_delta.clear();
            assert!(!output.shapes.is_empty());
        }
    }

    #[test]
    fn dropping_something_vortia_does_not_open_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "hello").unwrap();
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        drop_on(&mut app, &ctx, &file);
        assert!(app.stl.is_none());
        let notice = app.notice.clone().unwrap_or_default();
        assert!(notice.contains("notes.txt"), "{notice}");
        // An ordinary folder is not a case either.
        drop_on(&mut app, &ctx, dir.path());
        assert!(matches!(app.screen, Screen::Welcome));
    }

    #[test]
    fn updates_are_offered_by_the_menus_and_never_checked_by_a_test_run() {
        assert!(COMMANDS.iter().any(|(_, c)| *c == Cmd::CheckUpdates));
        let app = VortiaApp::with_prefs(Prefs::default(), None);
        // A new app has not asked GitHub anything, and no update window holds the keys.
        assert!(!app.check_updates_at_start);
        assert!(!app.updater.is_open());
        assert_eq!(app.updater.app().name, "Vortia");
    }

    #[test]
    fn the_command_search_offers_what_the_menus_do() {
        assert!(COMMANDS.iter().any(|(_, c)| *c == Cmd::Run));
        assert!(COMMANDS.iter().any(|(_, c)| *c == Cmd::Go(Tab::Conditions)));
        let labels: Vec<_> = COMMANDS.iter().map(|(l, _)| *l).collect();
        let mut unique = labels.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(labels.len(), unique.len());
    }

    #[test]
    fn the_status_bar_tells_the_state_of_the_run() {
        let dir = case_dir();
        let mut app = app_with(dir.path());
        let case = view(&mut app);
        assert_eq!(run_state(case), ("Ready".to_owned(), Tone::Info));
        case.outcome = Some(crate::session::Outcome::Failed("boom".into()));
        assert_eq!(run_state(case).1, Tone::Danger);
        case.outcome = Some(crate::session::Outcome::Stopped);
        assert_eq!(run_state(case).1, Tone::Warning);
        case.outcome = Some(crate::session::Outcome::Done);
        assert_eq!(run_state(case), ("Finished".to_owned(), Tone::Success));
    }

    #[test]
    fn every_engineering_tool_draws_in_both_themes_and_the_start_cards_open_the_page() {
        let ctx = Context::default();
        for theme in [crate::prefs::Theme::Light, crate::prefs::Theme::Dark] {
            let mut app = VortiaApp::with_prefs(
                Prefs {
                    theme,
                    ..Prefs::default()
                },
                None,
            );
            frame(&mut app, &ctx);
            for id in super::super::tools::all_ids() {
                app.perform(&ctx, Cmd::Tools);
                app.show_tools(id);
                frame(&mut app, &ctx);
                assert!(app.tools.is_some());
            }
            // A tool whose input is nonsense draws its message, and the page closes again.
            if let Some(toolbox) = app.tools.as_mut() {
                for field in toolbox.fields_mut() {
                    *field = "not a number".into();
                }
            }
            frame(&mut app, &ctx);
            app.tools = None;
            frame(&mut app, &ctx);
        }
    }

    #[test]
    fn home_the_case_and_the_search_draw_in_both_themes_with_everything_open() {
        let dir = case_dir();
        for theme in [crate::prefs::Theme::Light, crate::prefs::Theme::Dark] {
            let ctx = Context::default();
            let mut app = VortiaApp::with_prefs(
                Prefs {
                    theme,
                    recent: vec![dir.path().to_path_buf()],
                    ..Prefs::default()
                },
                None,
            );
            frame(&mut app, &ctx);
            app.open_case(dir.path()).unwrap();
            frame(&mut app, &ctx);
            view(&mut app).report = Convergence::parse(
                r#"{"status":"stabilizing","automatic":true,"stableSamples":1,"requiredSamples":5,"globalMass":1e-4,"iteration":12}"#,
            );
            for tab in [
                Tab::Geometry,
                Tab::Run,
                Tab::Mesh,
                Tab::Results,
                Tab::Conditions,
                Tab::Numerics,
                Tab::Schemes,
                Tab::Settings,
                Tab::Fluid,
                Tab::Turbulence,
                Tab::Transport,
            ] {
                view(&mut app).go(tab);
                frame(&mut app, &ctx);
            }
            view(&mut app).selection = Selection::Patch("nowhere".into());
            frame(&mut app, &ctx);
            app.home = true;
            frame(&mut app, &ctx);
            app.perform(&ctx, Cmd::New);
            assert!(app.new_case.is_some());
            frame(&mut app, &ctx);
            app.new_case = None;
            app.search = Some("run".into());
            frame(&mut app, &ctx);
            assert!(app.search.is_some());
        }
    }

    /// Every command is listed when nothing is typed: the list scrolls, so the box to type in stays
    /// on screen however many commands there are.
    #[test]
    fn the_command_search_fits_in_the_window() {
        let ctx = Context::default();
        let mut app = VortiaApp::with_prefs(Prefs::default(), None);
        app.search = Some(String::new());
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 720.0));
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(window),
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.ui(ui));
            output.textures_delta.clear();
        }
        let area = ctx
            .memory(|m| m.area_rect(Id::NULL.with("command-search")))
            .unwrap();
        assert!(window.contains_rect(area), "{area:?}");
    }

    #[test]
    fn every_kind_of_new_case_draws_in_both_themes_in_its_studio_or_on_its_page() {
        for theme in [crate::prefs::Theme::Light, crate::prefs::Theme::Dark] {
            let ctx = Context::default();
            let mut app = VortiaApp::with_prefs(
                Prefs {
                    theme,
                    ..Prefs::default()
                },
                None,
            );
            app.show_new("");
            frame(&mut app, &ctx);
            for key in [
                "channel",
                "duct",
                "tube-bank",
                "stirred-tank",
                "impeller",
                "elbow",
                "cavity",
                "enclosure",
                "plate",
                "airfoil",
                "airfoil-compressible",
                "planar",
                "nozzle",
                "jet",
                "sketch",
                "region",
                "body",
                "inside",
                "model",
            ] {
                app.show_new(key);
                frame(&mut app, &ctx);
                frame(&mut app, &ctx);
            }
        }
    }

    /// Keeps where an island of the frame being drawn is, for [`islands`].
    pub(in super::super) fn note_island(ctx: &Context, rect: egui::Rect) {
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Vec<egui::Rect>>(egui::Id::NULL.with("test-islands"))
                .push(rect);
        });
    }

    /// The islands of a frame of a window `size` points big.
    fn islands(app: &mut VortiaApp, ctx: &Context, size: egui::Vec2) -> Vec<egui::Rect> {
        ctx.data_mut(|d| d.remove::<Vec<egui::Rect>>(egui::Id::NULL.with("test-islands")));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        ctx.data(|d| d.get_temp(egui::Id::NULL.with("test-islands")))
            .unwrap_or_default()
    }

    #[test]
    fn the_islands_of_a_case_keep_the_gap_between_them_and_to_the_window() {
        let dir = case_dir();
        let ctx = Context::default();
        let mut app = app_with(dir.path());
        for size in [egui::vec2(1440.0, 900.0), egui::vec2(1100.0, 650.0)] {
            for tab in [Tab::Geometry, Tab::Mesh, Tab::Fluid, Tab::Run, Tab::Results] {
                view(&mut app).go(tab);
                // What an island measures is known a frame later.
                for _ in 0..3 {
                    islands(&mut app, &ctx, size);
                }
                let found = islands(&mut app, &ctx, size);
                assert!(
                    found.len() >= 3,
                    "what to do, its panel and the status: {found:?}"
                );
                for (i, a) in found.iter().enumerate() {
                    assert!(
                        a.right() <= size.x - layout::GAP + 0.5,
                        "{a:?} reaches the edge of a {size:?} window ({tab:?})"
                    );
                    for b in found.iter().skip(i + 1) {
                        let apart = (b.left() - a.right())
                            .max(a.left() - b.right())
                            .max(b.top() - a.bottom())
                            .max(a.top() - b.bottom());
                        assert!(
                            apart >= layout::GAP - 0.5,
                            "{a:?} and {b:?} are {apart} points apart ({tab:?}, {size:?})"
                        );
                    }
                }
            }
        }
    }
}
