// SPDX-License-Identifier: GPL-3.0-or-later
//! What a module shows before there is a study: start one from scratch, open one that was saved,
//! or pick one up again. The examples are there for whoever asks for them, folded away.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, vec2};
use nodalia_theme::engineering::{self as eng, Look, layout};
use nodalia_theme::{for_egui, icons, space};

use crate::i18n::tr;

/// One way of starting from scratch.
pub(super) struct New {
    pub name: &'static str,
    pub detail: &'static str,
}

/// The size of a way of starting.
const TILE: Vec2 = Vec2::new(264.0, 84.0);

/// What the page is for, as its bar and its cards say it.
pub(super) struct Module<'a> {
    pub icon: &'static str,
    pub name: &'a str,
    pub detail: &'a str,
    pub starts: &'a [New],
    /// The id, title and one-line description of each example.
    pub examples: &'a [(&'static str, &'static str, &'static str)],
}

/// What the person chose.
pub(super) enum Pick {
    Close,
    /// The entry of [`Module::starts`] with this index.
    New(usize),
    /// Open the file typed or picked.
    Open(PathBuf),
    /// Ask for a file.
    Browse,
    Example(&'static str),
}

pub(super) fn page(
    ui: &mut egui::Ui,
    look: &Look,
    module: &Module,
    recent: &[&super::recent_thumbs::Recent],
    path: &mut String,
    notice: Option<&str>,
) -> Option<Pick> {
    let p = &look.palette;
    let mut pick = None;
    if super::module_bar::header(ui, look, module.icon, module.name, module.detail, |_| {}) {
        pick = Some(Pick::Close);
    }
    let home = eng::home_look(look);
    nodalia_theme::office::section(ui, &home, tr("New study"), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(space::LG, space::LG);
            for (i, start) in module.starts.iter().enumerate() {
                if tile(ui, look, module.icon, tr(start.name), tr(start.detail)) {
                    pick = Some(Pick::New(i));
                }
            }
        });
    });
    nodalia_theme::office::section(ui, &home, tr("Open a study"), |ui| {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 260.0).clamp(160.0, 420.0);
            let field = ui.add(
                egui::TextEdit::singleline(path)
                    .frame(crate::app::field(ui))
                    .hint_text(tr("Study file"))
                    .desired_width(width),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button(tr("Open")).clicked() || enter) && !path.trim().is_empty() {
                pick = Some(Pick::Open(PathBuf::from(path.trim())));
            }
            if ui.button(tr("Browse files…")).clicked() {
                pick = Some(Pick::Browse);
            }
        });
        if let Some(notice) = notice {
            ui.add_space(space::SM);
            ui.colored_label(for_egui::color(p.status_danger_fg), notice);
        }
    });
    nodalia_theme::office::section(ui, &home, tr("Recent"), |ui| {
        let names: Vec<(String, String)> = recent.iter().map(|f| split(&f.path)).collect();
        let docs: Vec<eng::RecentDocument> = names
            .iter()
            .zip(recent)
            .map(|((name, folder), file)| eng::RecentDocument {
                name,
                folder,
                when: "",
                icon: module.icon,
                thumbnail: file.picture,
            })
            .collect();
        let empty = tr("Nothing here yet. Start a study or open one.");
        if let Some(file) =
            eng::recent_documents(ui, look, &docs, empty).and_then(|i| recent.get(i))
        {
            pick = Some(Pick::Open(file.path.clone()));
        }
    });
    if !module.examples.is_empty() {
        ui.add_space(space::LG);
        super::module_bar::section_with(ui, look, module.name, tr("Examples"), false, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (id, title, detail) in module.examples {
                    if ui.button(tr(title)).on_hover_text(tr(detail)).clicked() {
                        pick = Some(Pick::Example(id));
                    }
                }
            });
        });
    }
    pick
}

/// A way of starting: the module's sign, what it starts from, and one line about it.
fn tile(ui: &mut egui::Ui, look: &Look, icon: &str, name: &str, detail: &str) -> bool {
    let p = &look.palette;
    let (rect, response) = ui.allocate_exact_size(TILE, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let (fill, edge) = if response.hovered() {
        (p.control_bg_hover, p.accent_default)
    } else {
        (p.surface_raised, p.border_subtle)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        layout::ISLAND_RADIUS,
        for_egui::color(fill),
        Stroke::new(1.0, for_egui::color(edge)),
        StrokeKind::Inside,
    );
    let badge = Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(34.0, 34.0));
    painter.rect_filled(badge, 9.0, for_egui::color(p.accent_subtle));
    if let Some(glyph) = icons::get(icon) {
        icons::paint(
            painter,
            badge.shrink(7.0),
            glyph,
            icons::Style {
                accent: Some(for_egui::color(p.accent_default)),
                ..icons::Style::regular(for_egui::color(p.text_primary))
            },
        );
    }
    let left = badge.right() + 12.0;
    let width = rect.right() - left - 12.0;
    let name = painter.layout(
        name.to_owned(),
        eng::panel_title(),
        for_egui::color(p.text_primary),
        width,
    );
    let detail = painter.layout(
        detail.to_owned(),
        eng::caption(),
        for_egui::color(p.text_secondary),
        width,
    );
    let below = rect.top() + 14.0 + name.size().y + 3.0;
    painter.galley(
        Pos2::new(left, rect.top() + 14.0),
        name,
        for_egui::color(p.text_primary),
    );
    painter.galley(
        Pos2::new(left, below),
        detail,
        for_egui::color(p.text_secondary),
    );
    response.clicked()
}

fn split(file: &Path) -> (String, String) {
    let name = file.file_stem().map_or_else(
        || file.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let folder = file
        .parent()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    (name, folder)
}
