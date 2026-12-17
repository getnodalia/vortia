// SPDX-License-Identifier: GPL-3.0-or-later
//! The bar at the top of every module page (structures, heat, the engineering tools): its mark, its
//! name and what it is for on the left, its own actions and the way out on the right. One bar for
//! all of them, so a page is recognised before it is read.

use crate::i18n::tr;
use eframe::egui::{self, Align, Rect, RichText, Sense, Stroke, StrokeKind, vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{font_size, for_egui, icons, space};

/// The mark's side.
const MARK: f32 = 40.0;
/// The width under which a module's actions do not fit beside its title.
const ONE_LINE: f32 = 960.0;
/// The width under which a module's panel goes below its drawing instead of beside it.
const SIDE_BY_SIDE: f32 = 720.0;

/// Draws the bar. `actions` draws what belongs to the module (its examples, say) beside the Close
/// button. Returns whether the person asked to leave the page.
pub(super) fn header(
    ui: &mut egui::Ui,
    look: &Look,
    icon: &str,
    title: &str,
    subtitle: &str,
    actions: impl FnOnce(&mut egui::Ui),
) -> bool {
    let p = &look.palette;
    let mut close = false;
    let narrow = ui.available_width() < ONE_LINE;
    let mut actions = Some(actions);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(MARK, MARK), Sense::hover());
        let painter = ui.painter();
        painter.rect(
            rect,
            10.0,
            for_egui::color(p.accent_subtle),
            Stroke::new(1.0, for_egui::color(p.border_subtle)),
            StrokeKind::Inside,
        );
        if let Some(glyph) = icons::get(icon) {
            icons::paint(
                painter,
                Rect::from_center_size(rect.center(), vec2(MARK - 16.0, MARK - 16.0)),
                glyph,
                icons::Style {
                    accent: Some(for_egui::color(p.accent_default)),
                    ..icons::Style::regular(for_egui::color(p.text_primary))
                },
            );
        }
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                RichText::new(title)
                    .size(font_size::HEADLINE)
                    .strong()
                    .color(for_egui::color(p.text_primary)),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(subtitle)
                        .font(eng::caption())
                        .color(for_egui::color(p.text_secondary)),
                )
                .truncate(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr("Close")).clicked() {
                close = true;
            }
            if !narrow && let Some(actions) = actions.take() {
                actions(ui);
            }
        });
    });
    if let Some(actions) = actions {
        ui.horizontal_wrapped(actions);
    }
    close
}

/// A module's drawing and its panel: side by side when the window has room, else one under the
/// other. `panel` scrolls within the drawing's height when it is beside it.
pub(super) fn split<S>(
    ui: &mut egui::Ui,
    id: &str,
    height: f32,
    state: &mut S,
    drawing: impl FnOnce(&mut egui::Ui, &mut S),
    panel: impl FnOnce(&mut egui::Ui, &mut S),
) {
    let total = ui.available_width();
    if total < SIDE_BY_SIDE {
        drawing(ui, state);
        ui.add_space(space::LG);
        panel(ui, state);
        return;
    }
    let panel_width = (total * 0.32).clamp(300.0, 400.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            // The row puts its own spacing on both sides of the gap: count it, or the page
            // comes out wider than the window.
            let between = space::LG + 2.0 * ui.spacing().item_spacing.x;
            ui.set_width(total - panel_width - between);
            drawing(ui, state);
        });
        ui.add_space(space::LG);
        ui.vertical(|ui| {
            ui.set_width(panel_width);
            egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| panel(ui, state));
        });
    });
}

/// A panel of a module's side column that folds: a header with a chevron, and under it the island
/// with the controls. A folded panel stays folded while the page is open.
pub(super) fn section(
    ui: &mut egui::Ui,
    look: &Look,
    id: &str,
    title: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    section_with(ui, look, id, title, true, body);
}

/// A foldable panel that starts folded or open as `open_at_first` says, until the person decides.
pub(super) fn section_with(
    ui: &mut egui::Ui,
    look: &Look,
    id: &str,
    title: &str,
    open_at_first: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let p = &look.palette;
    let key = ui.make_persistent_id(("vortia_section", id));
    let open = ui
        .data(|d| d.get_temp::<bool>(key))
        .unwrap_or(open_at_first);
    let (rect, response) = ui.allocate_exact_size(
        vec2(
            ui.available_width(),
            nodalia_theme::engineering::layout::PANEL_HEADER,
        ),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(key, !open));
    }
    let painter = ui.painter();
    let ink = if response.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    if let Some(glyph) = icons::get(if open {
        "chevron-down"
    } else {
        "chevron-right"
    }) {
        icons::paint(
            painter,
            Rect::from_center_size(
                egui::pos2(rect.left() + 12.0, rect.center().y),
                vec2(14.0, 14.0),
            ),
            glyph,
            icons::Style::bold(for_egui::color(ink)),
        );
    }
    painter.text(
        egui::pos2(rect.left() + 26.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        eng::panel_title(),
        for_egui::color(p.text_primary),
    );
    if open {
        eng::island(look).show(ui, body);
    }
}

/// The tabs of a module page, in the ribbon's style: medium text, the accent's underline under
/// the one chosen, no box. Returns true when the person chose another.
pub(super) fn tabs<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    look: &Look,
    items: &[(T, &str)],
    current: &mut T,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (value, name) in items {
            if eng::ribbon_tab(ui, look, name, *current == *value).clicked() && *current != *value {
                *current = *value;
                changed = true;
            }
        }
    });
    changed
}

/// Lays a module page out over the whole window. Home keeps its pages to a reading column; a
/// drawing wants every pixel, so the page is drawn in a child that reaches the right edge of what
/// is visible. Returns what `page` returns.
pub(super) fn wide<R>(ui: &mut egui::Ui, page: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let from = ui.cursor().min;
    let right = (ui.clip_rect().right() - 40.0).max(from.x + 360.0);
    let area = Rect::from_min_max(from, egui::pos2(right, from.y + 100_000.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    let result = page(&mut inner);
    ui.advance_cursor_after_rect(inner.min_rect());
    result
}

/// The height a module's workspace may take so that the page it sits in, under the Home shell's
/// own padding, ends exactly at the window and never scrolls on its own.
pub fn fit_height(ui: &egui::Ui, min: f32, max: f32) -> f32 {
    // The page's bottom margin (32) and the island's gap below it, plus the module's own breathing room.
    const PAGE_BOTTOM: f32 = 32.0 + 8.0;
    (ui.ctx().content_rect().height() - ui.cursor().top() - PAGE_BOTTOM - nodalia_theme::space::LG)
        .clamp(min, max)
}
