//! The studio of New: the CAD in the engineering suite's shell, the one Torno and Forja wear.
//!
//! A drawn region and a modelled part are not filled in on a page. They get the whole window: a
//! ribbon of tools with their icons on top, the Browser of what is drawn on the left, the
//! canvas in the middle with the view bar floating over it, Properties on the right and the
//! status bar with the hint of the tool, the freedom of the sketch and the pointer's place.

use eframe::egui::{self, Align2, DragValue, Frame, Margin, RichText, Ui};
use nodalia_theme::engineering::{self as eng, Look, TreeRow, ViewItem, layout};
use nodalia_theme::{Palette, for_egui, space};
use vortia_sketch::Measure;

use super::{
    Ask, Cad, Kind, NewCase, Template, grid, region_canvas_in, row, small_tool, tool_columns, value,
};
use crate::i18n::{tr, trf};
use crate::region_editor::{Outline, RegionEditor, Relation, Role, Tool};

/// The width of the Browser and of Properties of a drawn region.
///
/// The canvas is what the studio is for, so the side panels take what their rows need and no
/// more: the drawing gets the rest of the window, and each panel can be put away.
const BROWSER: f32 = 208.0;
const PROPERTIES: f32 = 252.0;

/// The width the part's Browser (its features, each with its numbers) and Properties (the flow)
/// need.
const PART_BROWSER: f32 = 264.0;
const PART_PROPERTIES: f32 = 252.0;

/// The height under which Properties scrolls as one.
const SHORT: f32 = 560.0;

/// The space between two islands.
const ISLE: f32 = 12.0;

/// A side panel's width: its own on a wide window, a share of a narrow one.
fn side(ui: &Ui, full: f32) -> f32 {
    (ui.ctx().content_rect().width() * 0.23).clamp(176.0, full)
}

impl NewCase {
    /// Draws the studio over the whole window under the title bar. `notice` is what the last
    /// attempt to make the case said was wrong.
    pub(in crate::app) fn studio(
        &mut self,
        ui: &mut Ui,
        look: &Look,
        p: &Palette,
        notice: Option<&str>,
    ) -> Ask {
        let g = ISLE as i8;
        let island = || eng::island(look);
        let part = self.kind == Kind::Modelled;
        let mut ask = Ask::Nothing;
        if part {
            self.modelled.begin(ui.ctx());
        }

        egui::Panel::bottom("new_studio_status")
            .exact_size(layout::STATUS_BAR)
            .show_separator_line(false)
            .frame(Frame::NONE)
            .show(ui, |ui| self.status(ui, look, notice));

        egui::Panel::top("new_studio_ribbon")
            .exact_size(layout::RIBBON + 16.0 + ISLE)
            .show_separator_line(false)
            .frame(island().outer_margin(Margin {
                left: g,
                right: g,
                top: 0,
                bottom: g,
            }))
            .show(ui, |ui| ask = self.ribbon(ui, look, p));

        if !self.browser_shut {
            egui::Panel::left("new_studio_browser")
                .exact_size(side(ui, if part { PART_BROWSER } else { BROWSER }) + 16.0 + ISLE)
                .resizable(false)
                .show_separator_line(false)
                .frame(island().outer_margin(Margin {
                    left: g,
                    right: 0,
                    top: 0,
                    bottom: g,
                }))
                .show(ui, |ui| {
                    if part {
                        self.modelled.studio_browser(ui, look);
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("new_studio_browser_rows")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.region_browser(ui, look));
                    }
                });
        }

        if !self.properties_shut {
            egui::Panel::right("new_studio_properties")
                .exact_size(side(ui, if part { PART_PROPERTIES } else { PROPERTIES }) + 16.0 + ISLE)
                .resizable(false)
                .show_separator_line(false)
                .frame(island().outer_margin(Margin {
                    left: g,
                    right: g,
                    top: 0,
                    bottom: g,
                }))
                .show(ui, |ui| {
                    // On a short window the foot scrolls with the rest instead of squeezing it
                    // away.
                    if self.cad.is_some() {
                        self.region_properties(ui, look, true);
                        return;
                    }
                    if !part && ui.available_height() < SHORT {
                        egui::ScrollArea::both()
                            .id_salt("new_studio_short")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                self.region_properties(ui, look, false);
                                self.save_row_below(ui, look, p, &mut ask);
                            });
                        return;
                    }
                    // The folder and the button at the foot, the rest in the room that is left.
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        self.save_row(ui, look, p, &mut ask);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            if part {
                                self.modelled.studio_properties(ui, look);
                            } else {
                                self.region_properties(ui, look, true);
                            }
                        });
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(Frame::NONE.outer_margin(Margin {
                left: g,
                right: if self.properties_shut { g } else { 0 },
                top: 0,
                bottom: g,
            }))
            .show(ui, |ui| {
                if part {
                    self.modelled.studio_canvas(ui, p);
                } else {
                    self.region_canvas(ui, look);
                }
            });
        ask
    }

    // --- Ribbon ------------------------------------------------------------------------------

    fn ribbon(&mut self, ui: &mut Ui, look: &Look, p: &Palette) -> Ask {
        let mut ask = Ask::Nothing;
        let part = self.kind == Kind::Modelled;
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
        ui.horizontal(|ui| {
            eng::ribbon_tab(ui, look, if part { tr("Part") } else { tr("Sketch") }, true);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.ribbon_actions(ui, look, p, &mut ask);
            });
        });
        egui::ScrollArea::horizontal()
            .id_salt("new_studio_tools")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if part {
                        self.modelled.studio_ribbon(ui, look);
                    } else {
                        region_tools(ui, look, &mut self.region);
                    }
                });
            });
        ask
    }

    /// The buttons at the right of the ribbon's title, which depend on what the studio is for.
    fn ribbon_actions(&mut self, ui: &mut Ui, look: &Look, p: &Palette, ask: &mut Ask) {
        let back = |ui: &mut Ui, text: &str| {
            ui.add(
                egui::Button::new(
                    RichText::new(format!("‹  {text}"))
                        .color(for_egui::color(look.palette.accent_text)),
                )
                .frame(false),
            )
            .clicked()
        };
        match self.cad {
            None => {
                if super::super::accent_button(ui, p, tr("Create case")).clicked() {
                    *ask = Ask::Create;
                }
                ui.add_space(space::SM);
                if back(ui, tr("All cases")) {
                    self.leave();
                }
                // On the title's line, where a narrow window still shows it.
                if self.kind == Kind::Region {
                    ui.add_space(space::SM);
                    if let Some(to) = super::super::studies::study_menu(ui, "fluids") {
                        self.send = Some(to);
                    }
                }
            }
            Some(Cad::Study(_)) => {
                // An open outline cannot be studied: the page would go on with the old one.
                let closed = self.region.open_because().is_none();
                let done = ui.add_enabled_ui(closed, |ui| {
                    super::super::accent_button(ui, p, tr("Done")).clicked()
                });
                if done.inner {
                    self.left = Some(true);
                }
                ui.add_space(space::SM);
                if back(ui, tr("Discard changes")) {
                    self.left = Some(false);
                }
            }
            Some(Cad::Free) => {
                if let Some(to) = super::super::studies::study_menu(ui, "") {
                    self.send = Some(to);
                }
                ui.add_space(space::SM);
                if back(ui, tr("Home")) {
                    self.left = Some(false);
                }
            }
        }
    }

    // --- Browser -----------------------------------------------------------------------------

    /// The sketch as a tree, and the names of its edges, which say what each one does.
    fn region_browser(&mut self, ui: &mut Ui, look: &Look) {
        let palette = &look.palette;
        eng::panel_header(ui, look, tr("Browser"), |_| {});
        let edges = self.region.drawing().len();
        let points = self.region.points().len();
        let held = self.region.markers().len();
        let sketch = tr("Sketch");
        let edges_label = trf("{} edges", &[&edges]);
        let points_label = trf("{} points", &[&points]);
        let held_label = trf("{} constraints", &[&held]);
        let rows = [
            (0, Some(true), "sketch", sketch),
            (1, None, "line", edges_label.as_str()),
            (1, None, "point", points_label.as_str()),
            (1, None, "constraint", held_label.as_str()),
        ];
        for (depth, expanded, icon, label) in rows {
            let _ = eng::tree_row(
                ui,
                look,
                &TreeRow {
                    depth,
                    expanded,
                    icon,
                    label,
                    selected: false,
                    muted: depth > 0,
                },
            );
        }
        ui.add_space(space::MD);
        if self.kind == Kind::Sketch {
            return;
        }
        eng::panel_header(ui, look, tr("Edge names"), |_| {});
        if self.cad.is_none() {
            ui.label(
                RichText::new(tr("inlet, outlet or symmetry; any other name is a wall."))
                    .font(eng::caption())
                    .color(for_egui::color(palette.text_secondary)),
            );
        }
        ui.add_space(space::SM);
        let mut rename = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (entity, mut name) in self.region.names() {
                    ui.horizontal(|ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        let colour = match Role::of(&name) {
                            Role::Inlet => for_egui::color(palette.accent_default),
                            Role::Outlet => ui.visuals().warn_fg_color,
                            Role::Symmetry => for_egui::color(palette.text_secondary),
                            Role::Wall => for_egui::color(palette.text_primary),
                        };
                        ui.painter().circle_filled(dot.center(), 4.0, colour);
                        let hint = trf("Edge {}", &[&entity]);
                        let answer = ui.add(
                            egui::TextEdit::singleline(&mut name)
                                .frame(crate::app::field(ui))
                                .id_salt(("studio_edge", entity))
                                .hint_text(hint)
                                .desired_width(ui.available_width()),
                        );
                        if answer.changed() {
                            rename = Some((entity, name.clone()));
                        }
                    });
                }
            });
        // A refused name keeps the sketch as it was and says why in the status bar.
        if let Some((entity, name)) = rename {
            let _ = self.region.rename(entity, &name);
        }
    }

    // --- Properties --------------------------------------------------------------------------

    fn region_properties(&mut self, ui: &mut Ui, look: &Look, scrolls: bool) {
        if scrolls {
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| self.region_sections(ui, look));
        } else {
            self.region_sections(ui, look);
        }
    }

    fn region_sections(&mut self, ui: &mut Ui, look: &Look) {
        eng::panel_header(ui, look, self.region.tool.title(), |_| {});
        self.tool_options(ui);
        ui.add_space(space::MD);

        eng::panel_header(ui, look, tr("Dimensions"), |_| {});
        self.dimensions(ui, look);
        ui.add_space(space::MD);

        eng::panel_header(ui, look, tr("Sketch"), |_| {});
        self.sketch_file(ui);
        if self.cad.is_some() {
            return;
        }
        ui.add_space(space::MD);

        eng::panel_header(ui, look, tr("The flow"), |_| {});
        if self.kind == Kind::Sketch {
            self.wall_flow(ui);
            return;
        }
        grid(ui, "studio_flow", |ui| {
            row(ui, tr("Size of the triangles"), |ui| {
                value(ui, &mut self.drawn.cell_size, "mm")
            });
            row(ui, tr("Inlet speed"), |ui| {
                value(ui, &mut self.drawn.speed, "m/s")
            });
            row(ui, tr("Viscosity"), |ui| {
                value(ui, &mut self.drawn.viscosity, "m²/s")
            });
        });
    }

    /// What the tool in use needs beside the clicks.
    fn tool_options(&mut self, ui: &mut Ui) {
        let editor = &mut self.region;
        grid(ui, "studio_tool", |ui| {
            match editor.tool {
                Tool::Offset => row(ui, tr("Distance"), |ui| {
                    ui.add(
                        egui::DragValue::new(&mut editor.offset)
                            .speed(0.5)
                            .range(0.1..=10000.0)
                            .suffix(" mm"),
                    );
                }),
                Tool::Array => {
                    let (columns, rows, dx, dy) = &mut editor.array;
                    row(ui, tr("Columns"), |ui| {
                        ui.add(egui::DragValue::new(columns).range(1..=100));
                    });
                    row(ui, tr("Rows"), |ui| {
                        ui.add(egui::DragValue::new(rows).range(1..=100));
                    });
                    row(ui, tr("Step x"), |ui| {
                        ui.add(egui::DragValue::new(dx).suffix(" mm"));
                    });
                    row(ui, tr("Step y"), |ui| {
                        ui.add(egui::DragValue::new(dy).suffix(" mm"));
                    });
                }
                Tool::Polar => row(ui, tr("Copies"), |ui| {
                    ui.add(egui::DragValue::new(&mut editor.around).range(2..=360));
                }),
                Tool::Polygon => row(ui, tr("Sides"), |ui| {
                    ui.add(DragValue::new(&mut editor.sides).range(3..=vortia_sketch::MAX_SIDES));
                }),
                Tool::Fillet => row(ui, tr("Radius"), |ui| {
                    ui.add(
                        DragValue::new(&mut editor.radius)
                            .speed(0.5)
                            .range(0.1..=10000.0)
                            .suffix(" mm"),
                    );
                }),
                Tool::Chamfer => row(ui, tr("Distance"), |ui| {
                    ui.add(
                        DragValue::new(&mut editor.distance)
                            .speed(0.5)
                            .range(0.1..=10000.0)
                            .suffix(" mm"),
                    );
                }),
                Tool::Dimension => row(ui, tr("Measure"), |ui| {
                    for (measure, label) in [
                        (Measure::Distance, tr("Distance")),
                        (Measure::Along, tr("Along x")),
                        (Measure::Height, tr("Height")),
                    ] {
                        ui.selectable_value(&mut editor.measure, measure, label);
                    }
                }),
                _ => {}
            }
            row(ui, tr("Grid"), |ui| {
                ui.add(
                    DragValue::new(&mut editor.grid)
                        .speed(0.5)
                        .range(0.0..=1000.0)
                        .suffix(" mm"),
                );
            });
        });
        ui.label(RichText::new(editor.tool.hint(editor.progress(), editor.relation)).weak());
    }

    /// The dimensions that hold the sketch, each editable and removable.
    fn dimensions(&mut self, ui: &mut Ui, look: &Look) {
        let mut edit = None;
        let mut remove = None;
        let dimensions = self.region.dimensions();
        if dimensions.is_empty() {
            ui.label(
                RichText::new(tr(
                    "None yet: pick the Dimension tool and click two points.",
                ))
                .weak(),
            );
        }
        // One under the other, the name on top: they read "Length, point 0 to 1", which is wider
        // than a column of a grid in Properties, and a panel's contents never overflow it.
        for mut d in dimensions {
            let speed = 0.01 * d.value.abs().max(1.0);
            ui.label(RichText::new(&d.label).weak());
            ui.horizontal(|ui| {
                if ui
                    .add(
                        DragValue::new(&mut d.value)
                            .speed(speed)
                            .suffix(format!(" {}", d.unit))
                            .max_decimals(4),
                    )
                    .changed()
                {
                    edit = Some((d.index, d.value));
                }
                if eng::status_toggle(ui, look, "close", tr("Remove"), false)
                    .on_hover_text(tr("Remove"))
                    .clicked()
                {
                    remove = Some(d.index);
                }
            });
            ui.add_space(space::XS);
        }
        // A refused edit keeps the sketch as it was and says why in the status bar.
        if let Some((index, v)) = edit {
            let _ = self.region.set_dimension(index, v);
        }
        if let Some(index) = remove {
            let _ = self.region.remove_dimension(index);
        }
    }

    /// Where the drawing starts from, and the saved sketch to open.
    fn sketch_file(&mut self, ui: &mut Ui) {
        grid(ui, "studio_start", |ui| {
            row(ui, tr("Start from"), |ui| {
                if self.kind == Kind::Sketch {
                    egui::ComboBox::from_id_salt("studio_wall_template")
                        .selected_text(self.template.title())
                        .show_ui(ui, |ui| {
                            for template in Template::ALL {
                                if ui
                                    .selectable_label(self.template == template, template.title())
                                    .clicked()
                                    && self.template != template
                                {
                                    self.template = template;
                                    self.region = super::wall_editor(template);
                                }
                            }
                        });
                    return;
                }
                egui::ComboBox::from_id_salt("studio_outline")
                    .selected_text(self.region.outline.title())
                    .show_ui(ui, |ui| {
                        for outline in Outline::ALL {
                            if ui
                                .selectable_label(self.region.outline == outline, outline.title())
                                .clicked()
                                && self.region.outline != outline
                            {
                                self.region.restart(outline);
                            }
                        }
                    });
            });
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.region_file)
                    .frame(crate::app::field(ui))
                    .hint_text(tr("A saved sketch"))
                    .desired_width((ui.available_width() - 116.0).max(80.0)),
            );
            if ui.button(tr("Open sketch")).clicked() {
                // A refusal stays in the editor's `problem`, which the status bar shows.
                let _ = self
                    .region
                    .open(std::path::Path::new(self.region_file.trim()));
            }
        });
    }

    /// The same foot, read from the top down.
    fn save_row_below(&mut self, ui: &mut Ui, look: &Look, p: &Palette, ask: &mut Ask) {
        ui.label(
            RichText::new(tr("Where it is saved"))
                .font(eng::caption())
                .color(for_egui::color(look.palette.text_secondary)),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.folder)
                .frame(crate::app::field(ui))
                .hint_text(tr("Folder for the new case"))
                .desired_width(ui.available_width()),
        );
        if super::super::accent_button(ui, p, tr("Create case")).clicked() {
            *ask = Ask::Create;
        }
    }

    /// The folder the case goes in, at the foot of Properties, with the button that makes it.
    fn save_row(&mut self, ui: &mut Ui, look: &Look, p: &Palette, ask: &mut Ask) {
        if super::super::accent_button(ui, p, tr("Create case")).clicked() {
            *ask = Ask::Create;
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.folder)
                .frame(crate::app::field(ui))
                .hint_text(tr("Folder for the new case"))
                .desired_width(ui.available_width()),
        );
        ui.label(
            RichText::new(tr("Where it is saved"))
                .font(eng::caption())
                .color(for_egui::color(look.palette.text_secondary)),
        );
    }

    // --- Canvas ------------------------------------------------------------------------------

    /// The sketch on all the room there is, with the view bar floating at the foot of it.
    fn region_canvas(&mut self, ui: &mut Ui, look: &Look) {
        let size = ui.available_size();
        let rect = egui::Rect::from_min_size(ui.cursor().min, size);
        self.cursor = region_canvas_in(ui, &mut self.region, size);
        let editor = &mut self.region;
        let items = [
            ViewItem::Tool {
                icon: "fit",
                name: tr("Fit view"),
                active: false,
            },
            ViewItem::Tool {
                icon: "grid",
                name: tr("Grid"),
                active: editor.grid > 0.0,
            },
            ViewItem::Tool {
                icon: "snap",
                name: tr("Object snap"),
                active: editor.snaps,
            },
            ViewItem::Tool {
                icon: "ortho",
                name: tr("Ortho"),
                active: editor.ortho,
            },
            ViewItem::Separator,
            ViewItem::Tool {
                icon: "undo",
                name: tr("Undo"),
                active: false,
            },
            ViewItem::Tool {
                icon: "redo",
                name: tr("Redo"),
                active: false,
            },
        ];
        let clicked = egui::Area::new(egui::Id::NULL.with("new_studio_view_bar"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(rect.center().x, rect.bottom() - 14.0))
            .show(ui.ctx(), |ui| eng::view_bar(ui, look, &items))
            .inner;
        match clicked {
            Some(0) => editor.fit(),
            Some(1) => editor.grid = if editor.grid > 0.0 { 0.0 } else { 5.0 },
            Some(2) => editor.snaps = !editor.snaps,
            Some(3) => editor.ortho = !editor.ortho,
            Some(5) => {
                editor.undo();
            }
            Some(6) => {
                editor.redo();
            }
            _ => {}
        }
        egui::Area::new(egui::Id::NULL.with("new_studio_command"))
            .order(egui::Order::Foreground)
            .pivot(Align2::LEFT_TOP)
            .fixed_pos(rect.min + egui::vec2(12.0, 12.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(for_egui::color(look.palette.surface_raised))
                    .stroke(egui::Stroke::new(
                        1.0,
                        for_egui::color(look.palette.border_subtle),
                    ))
                    .corner_radius(egui::CornerRadius::same(eng::layout::ISLAND_RADIUS as u8))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| super::command_line(ui, editor));
            });
    }

    // --- Status ------------------------------------------------------------------------------

    fn status(&mut self, ui: &mut Ui, look: &Look, notice: Option<&str>) {
        let p = &look.palette;
        let part = self.kind == Kind::Modelled;
        let danger = for_egui::color(p.status_danger_fg);
        let cursor = self.cursor;
        let features = self.modelled.feature_count();
        let (browser_shut, properties_shut) = (&mut self.browser_shut, &mut self.properties_shut);
        let editor = &mut self.region;
        let warn = ui.visuals().warn_fg_color;
        let secondary = for_egui::color(p.text_secondary);
        // What the bar says on the left: a refusal first, then what is missing, then the hint.
        let (text, colour) = if let Some(notice) = notice {
            (notice.to_owned(), danger)
        } else if part {
            (trf("{} features", &[&features]), secondary)
        } else if let Some(problem) = &editor.problem {
            (problem.clone(), danger)
        } else if let Some(why) = editor.open_because() {
            (why, warn)
        } else if let Some(missing) = editor.missing() {
            (missing.to_owned(), warn)
        } else {
            (
                editor
                    .tool
                    .hint(editor.progress(), editor.relation)
                    .to_owned(),
                secondary,
            )
        };
        eng::status_bar(
            ui,
            |ui| {
                ui.label(RichText::new(text).color(colour));
            },
            |ui| {
                // Drawn from the right edge: the first thing is the last on the bar, so the
                // panels' switches stand where the panels do.
                for (switch, icon, name) in [
                    (&mut *properties_shut, "panel-right", tr("Properties")),
                    (&mut *browser_shut, "sidebar", tr("Browser")),
                ] {
                    if eng::status_toggle(ui, look, icon, name, !*switch)
                        .on_hover_text(name)
                        .clicked()
                    {
                        *switch = !*switch;
                    }
                }
                ui.add_space(space::SM);
                if part {
                    return;
                }
                if let Some((x, y)) = cursor {
                    eng::status_value(ui, look, &format!("x {x:.2}   y {y:.2} mm"));
                }
                if eng::status_toggle(ui, look, "grid", tr("Grid"), editor.grid > 0.0).clicked() {
                    editor.grid = if editor.grid > 0.0 { 0.0 } else { 5.0 };
                }
                if let Some(free) = editor.freedom() {
                    let text = if free == 0 {
                        tr("Fully defined").to_owned()
                    } else {
                        trf("{} degrees of freedom", &[&free])
                    };
                    ui.label(RichText::new(text).color(for_egui::color(p.text_secondary)));
                }
            },
        );
    }
}

/// Draw, modify, transform and hold, as the ribbon of a sketch has them: one large tool where a
/// group has a main one and the rest small beside it, three to a column, each named in full when
/// pointed at. The relations join them while the Constrain tool is the one in use.
fn region_tools(ui: &mut Ui, look: &Look, editor: &mut RegionEditor) {
    for (title, tools) in [
        (tr("Draw"), &Tool::DRAW[..]),
        (tr("Modify"), &Tool::MODIFY[..]),
        (tr("Transform"), &Tool::TRANSFORM[..]),
        (tr("Hold"), &Tool::HOLD[..]),
    ] {
        eng::ribbon_group(ui, look, title, |ui| {
            let mut pick = None;
            tool_columns(ui, tools, editor.tool, &mut pick);
            if let Some(tool) = pick
                && editor.tool != tool
            {
                editor.set_tool(tool);
            }
        });
    }
    if editor.tool == Tool::Constrain {
        eng::ribbon_group(ui, look, tr("Relations"), |ui| {
            for relation in Relation::ALL {
                if small_tool(
                    ui,
                    relation.icon(),
                    relation.title(),
                    editor.relation == relation,
                )
                .clicked()
                    && editor.relation != relation
                {
                    editor.relation = relation;
                    editor.cancel();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodalia_theme::{Accent, Mode};

    #[test]
    fn the_studio_draws_in_both_themes_with_either_side_panel_put_away() {
        let base = tempfile::tempdir().unwrap();
        for mode in [Mode::Light, Mode::Dark] {
            let p = mode.palette_with(Accent::Vortia);
            let look = Look::new(p);
            for key in ["region", "model"] {
                for (browser_shut, properties_shut) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let mut form = NewCase::new(base.path());
                    assert!(form.choose_named(key));
                    form.browser_shut = browser_shut;
                    form.properties_shut = properties_shut;
                    let ctx = egui::Context::default();
                    for _ in 0..2 {
                        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                            let _ = form.studio(ui, &look, &p, None);
                        });
                        out.textures_delta.clear();
                    }
                    assert_eq!(form.browser_shut, browser_shut);
                    assert_eq!(form.properties_shut, properties_shut);
                }
            }
        }
    }

    #[test]
    fn the_side_panels_leave_the_canvas_most_of_a_laptop_screen() {
        // A 1280 point window: what is not a side panel, a margin or a gap is the drawing's.
        let sides = BROWSER + PROPERTIES + 2.0 * (16.0 + layout::GAP);
        assert!(1280.0 - sides > 0.55 * 1280.0, "{sides}");
        let part = PART_BROWSER + PART_PROPERTIES + 2.0 * (16.0 + layout::GAP);
        assert!(1280.0 - part > 0.5 * 1280.0, "{part}");
    }
}
