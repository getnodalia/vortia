// SPDX-License-Identifier: GPL-3.0-or-later
//! What a module shows before there is a study: start one from scratch, pick one up again or open
//! one that was saved. The examples are there for whoever asks for them, folded away.

use std::path::PathBuf;

use eframe::egui::{self, Painter, Rect};
use nodalia_theme::engineering::home as page;
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::for_egui;

use super::case_art::{self, Art};
use super::home::{self, Open};
use super::recent_thumbs::Recent;
use super::workspace::Mode;
use crate::i18n::tr;

/// One way of starting from scratch.
pub(super) struct New {
    pub art: Art,
    pub name: &'static str,
    pub detail: &'static str,
}

/// What the page is for.
pub(super) struct Module<'a> {
    pub mode: Mode,
    pub starts: &'a [New],
    /// The id, title and one-line description of each example.
    pub examples: &'a [(&'static str, &'static str, &'static str)],
}

/// What the page shows of the app, and what it changes there.
pub(super) struct List<'a> {
    pub recent: &'a [Recent],
    /// The path being typed.
    pub path: &'a mut String,
    /// Whether the recent files are rows.
    pub rows: &'a mut bool,
    pub notice: Option<&'a str>,
}

/// What the person chose.
pub(super) enum Pick {
    /// The entry of [`Module::starts`] with this index.
    New(usize),
    /// Open the file typed or picked.
    Open(PathBuf),
    /// Ask for a file, or for a folder.
    Browse(bool),
    Example(&'static str),
}

pub(super) fn page(
    ui: &mut egui::Ui,
    look: &Look,
    module: &Module,
    recent: &[&Recent],
    list: &mut List,
) -> Option<Pick> {
    let words = module.mode.entry();
    page::greeting(ui, look, words.name, words.line);
    home::notice(ui, look, list.notice);
    let arts: Vec<_> = module
        .starts
        .iter()
        .map(|s| move |painter: &Painter, at: Rect| case_art::paint(painter, at, look, s.art))
        .collect();
    let starts: Vec<page::Start> = arts
        .iter()
        .zip(module.starts)
        .map(|(art, start)| page::Start {
            art,
            name: tr(start.name),
            detail: tr(start.detail),
        })
        .collect();
    let mut pick = page::section(
        ui,
        look,
        tr("New study"),
        |_| {},
        |ui| page::starts(ui, look, &starts, |_, _| {}),
    )
    .map(Pick::New);
    let open = home::recents(ui, look, recent, list.rows);
    pick = examples(ui, look, module).map(Pick::Example).or(pick);
    let open = home::open_row(ui, look, list.path).or(open);
    match open {
        Some(Open::Path(path)) => Some(Pick::Open(path)),
        Some(Open::Pick { folder }) => Some(Pick::Browse(folder)),
        None => pick,
    }
}

/// The examples, listed once they are asked for.
fn examples(ui: &mut egui::Ui, look: &Look, module: &Module) -> Option<&'static str> {
    if module.examples.is_empty() {
        return None;
    }
    let id = egui::Id::NULL.with(("vortia-examples", module.mode.entry().icon));
    let open = ui.data(|d| d.get_temp(id).unwrap_or(false));
    let mut turned = false;
    let picked = page::section(
        ui,
        look,
        tr("Examples"),
        |ui| {
            let word = if open { tr("Hide") } else { tr("Show") };
            turned = link(ui, look, word);
        },
        |ui| {
            if !open {
                return None;
            }
            let rows: Vec<page::File> = module
                .examples
                .iter()
                .map(|(_, title, detail)| page::File {
                    app: None,
                    name: tr(title),
                    place: if title == detail { "" } else { tr(detail) },
                    when: "",
                    note: "",
                })
                .collect();
            page::files(ui, look, &rows, |_, _| {})
        },
    );
    ui.data_mut(|d| d.insert_temp(id, open ^ turned));
    picked
        .and_then(|i| module.examples.get(i))
        .map(|(id, ..)| *id)
}

/// Words that do something, without a button around them. True when they were clicked.
pub(super) fn link(ui: &mut egui::Ui, look: &Look, text: &str) -> bool {
    let ink = for_egui::color(look.palette.accent_text);
    let words = egui::RichText::new(text).font(eng::label()).color(ink);
    ui.add(egui::Button::new(words).frame(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}
