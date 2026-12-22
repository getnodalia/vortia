//! The Preferences window: the modal, the sidebar with its groups and the rows are the suite's own
//! (`nodalia_theme::engineering::preferences`), the same as in Circuito, Ábaco and Forja. Every
//! change applies at once and is kept in the preferences file; nothing here needs a restart.

use eframe::egui::{
    self, Color32, ComboBox, Context, DragValue, Pos2, Sense, Stroke, StrokeKind, Ui, vec2,
};
use nodalia_theme::engineering::preferences::{self as prefs_ui, Cx};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::thumbs::{self, Thumbs};
use nodalia_theme::{about, for_egui, space};

use super::{SHORTCUTS, VortiaApp, palette, theme_label};
use crate::i18n::{Choice, tr, trf};
use crate::player::SPEED_NAMES;
use crate::prefs::{
    ColourScale, DIGITS_MAX, DIGITS_MIN, Prefs, RECENT_MAX, RECENT_MIN, SCALE_MAX, SCALE_MIN,
    SCALE_STEP, SPEED_MAX, SPEED_MIN, Theme,
};

/// How wide the strip that shows a colour scale is.
const STRIP_WIDTH: f32 = 200.0;

/// The sections, in the order of the suite's Preferences: the interface, then the work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    General,
    Appearance,
    Files,
    Shortcuts,
    Updates,
    View,
    Navigation,
    Playback,
    Units,
    Performance,
}

impl Section {
    const ALL: [Section; 10] = [
        Section::General,
        Section::Appearance,
        Section::Files,
        Section::Shortcuts,
        Section::Updates,
        Section::View,
        Section::Navigation,
        Section::Playback,
        Section::Units,
        Section::Performance,
    ];

    fn key(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Appearance => "appearance",
            Section::Files => "files",
            Section::Shortcuts => "shortcuts",
            Section::Updates => "updates",
            Section::View => "view",
            Section::Navigation => "navigation",
            Section::Playback => "playback",
            Section::Units => "units",
            Section::Performance => "performance",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    fn label(self) -> &'static str {
        match self {
            Section::General => tr("General"),
            Section::Appearance => tr("Appearance"),
            Section::Files => tr("Files"),
            Section::Shortcuts => tr("Keyboard shortcuts"),
            Section::Updates => tr("Updates"),
            Section::View => tr("View"),
            Section::Navigation => tr("Navigation"),
            Section::Playback => tr("Playback"),
            Section::Units => tr("Units and precision"),
            Section::Performance => tr("Performance"),
        }
    }

    fn group(self) -> &'static str {
        match self {
            Section::General
            | Section::Appearance
            | Section::Files
            | Section::Shortcuts
            | Section::Updates => tr("Interface"),
            _ => tr("Design"),
        }
    }
}

fn colours_label(colours: ColourScale) -> &'static str {
    match colours {
        ColourScale::Rainbow => tr("Rainbow"),
        ColourScale::Viridis => tr("Viridis"),
        ColourScale::Greys => tr("Greys"),
    }
}

/// A strip of the colour scale, for the choice to be seen and not only named.
fn scale_strip(ui: &mut egui::Ui, colours: ColourScale, reverse: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(STRIP_WIDTH, 14.0), Sense::hover());
    let steps = 48;
    let width = rect.width() / steps as f32;
    for n in 0..steps {
        let [r, g, b] = crate::fieldview::directed(colours, reverse, n as f32 / (steps - 1) as f32);
        let left = rect.left() + n as f32 * width;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                Pos2::new(left, rect.top()),
                Pos2::new(left + width + 0.5, rect.bottom()),
            ),
            0.0,
            Color32::from_rgb(r, g, b),
        );
    }
    ui.painter().rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        StrokeKind::Inside,
    );
}

/// A yes or no row.
fn flag(ui: &mut Ui, cx: &Cx, label: &str, hint: &str, value: &mut bool) {
    cx.row(ui, label, hint, |ui| ui.checkbox(value, ""));
}

/// A row whose choices are all in sight. Rows lay out from the right, so they go in backwards.
fn choices<T: Copy + PartialEq>(
    ui: &mut Ui,
    cx: &Cx,
    label: &str,
    hint: &str,
    value: &mut T,
    options: &[(T, String)],
) {
    cx.row(ui, label, hint, |ui| {
        for (option, name) in options.iter().rev() {
            ui.selectable_value(value, *option, name);
        }
    });
}

/// A speed in percent of the normal one.
fn speed(ui: &mut Ui, cx: &Cx, label: &str, hint: &str, value: &mut u16) {
    cx.row(ui, label, hint, |ui| {
        ui.add(
            DragValue::new(value)
                .range(SPEED_MIN..=SPEED_MAX)
                .suffix(" %"),
        );
    });
}

impl VortiaApp {
    /// The window. Returns whether it should close.
    pub(super) fn preferences_window(&mut self, ctx: &Context) -> bool {
        let look = Look::new(palette(ctx));
        let screen = ctx.content_rect().size();
        let width = (screen.x - 80.0).clamp(560.0, 860.0);
        let height = (screen.y - 190.0).clamp(280.0, 520.0);
        let frame = eng::island(&look).inner_margin(16).stroke(Stroke::new(
            1.0,
            for_egui::color(look.palette.border_subtle),
        ));
        let before = self.prefs.clone();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("preferences")).frame(frame);
        let response = modal.show(ctx, |ui| {
            ui.set_width(width.min(screen.x - 40.0));
            let id = egui::Id::NULL.with("vortia-preferences-state");
            let close_id = id.with("close");
            close = about::heading(ui, &eng::about_look(&look), tr("Preferences"), close_id).closed;
            ui.add_space(6.0);
            let pages: Vec<prefs_ui::Page> = Section::ALL
                .iter()
                .map(|s| prefs_ui::Page::new(s.key(), s.label(), s.group()))
                .collect();
            let mut state: prefs_ui::State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            if Section::from_key(&state.page).is_none() {
                state.page = self.pref_section.key().to_owned();
            }
            let labels = prefs_ui::Labels {
                search: tr("Search settings"),
                no_match: tr("No setting matches"),
            };
            ui.allocate_ui(vec2(width - 40.0, height), |ui| {
                prefs_ui::show(ui, &look, &pages, &mut state, &labels, |ui, cx, key| {
                    if let Some(section) = Section::from_key(key) {
                        self.preferences_page(ui, cx, section);
                    }
                });
            });
            if let Some(section) = Section::from_key(&state.page) {
                self.pref_section = section;
            }
            ui.data_mut(|d| d.insert_temp(id, state));
        });
        if self.prefs != before {
            self.prefs_changed(ctx, &before);
        }
        close || response.should_close()
    }

    /// Applies what changed in the preferences and keeps them.
    pub(super) fn prefs_changed(&mut self, ctx: &Context, before: &Prefs) {
        self.apply_theme(ctx);
        if self.prefs.lang != before.lang {
            crate::i18n::apply(self.prefs.lang);
        }
        self.prefs.trim_recent();
        self.apply_display(ctx);
        self.save_prefs();
    }

    /// Hands the display and run choices to the parts that draw and solve.
    pub(super) fn apply_display(&self, ctx: &Context) {
        let p = &self.prefs;
        ctx.set_zoom_factor(f32::from(p.ui_scale) / 100.0);
        crate::fieldview::configure(p.colours, p.reverse_colours, p.digits);
        crate::viewer::set_default_cell_edges(p.cell_edges);
        crate::gestures::configure(p.orbit_speed, p.zoom_speed, p.invert_wheel);
        crate::player::configure(p.play_loop, p.play_speed);
        vortia_fv::set_thread_limit(usize::from(p.threads));
    }

    fn preferences_page(&mut self, ui: &mut Ui, cx: &Cx, section: Section) {
        let p = &mut self.prefs;
        match section {
            Section::General => cx.section(ui, tr("General"), |ui| general_page(ui, cx, p)),
            Section::Appearance => cx.section(ui, tr("Theme"), |ui| appearance_page(ui, cx, p)),
            Section::Files => cx.section(ui, tr("Cases"), |ui| {
                files_page(ui, cx, p, &mut self.pictures.thumbs);
            }),
            Section::Shortcuts => shortcuts_page(ui, cx),
            Section::Updates => cx.section(ui, tr("Updates"), |ui| self.updates_page(ui, cx)),
            Section::View => cx.section(ui, tr("Fields"), |ui| view_page(ui, cx, p)),
            Section::Navigation => {
                cx.section(ui, tr("Navigation"), |ui| navigation_page(ui, cx, p));
            }
            Section::Playback => cx.section(ui, tr("Playback"), |ui| playback_page(ui, cx, p)),
            Section::Units => cx.section(ui, tr("Numbers"), |ui| units_page(ui, cx, p)),
            Section::Performance => cx.section(ui, tr("Run"), |ui| performance_page(ui, cx, p)),
        }
    }

    fn updates_page(&mut self, ui: &mut Ui, cx: &Cx) {
        flag(
            ui,
            cx,
            tr("Look for a new version when Vortia starts"),
            tr("Looks for a new release in the background"),
            &mut self.prefs.check_updates,
        );
        let version = trf("Version {}", &[&env!("CARGO_PKG_VERSION")]);
        cx.row(ui, tr("Look for a new version now"), &version, |ui| {
            if ui.button(tr("Check for updates…")).clicked() {
                self.updater.check_now(ui.ctx());
            }
        });
    }
}

fn general_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let hint = tr("The menu bar the desktop owns changes language at the next start.");
    cx.row(ui, tr("Interface language"), hint, |ui| {
        ComboBox::from_id_salt("language")
            .selected_text(p.lang.label())
            .show_ui(ui, |ui| {
                for lang in Choice::ALL {
                    ui.selectable_value(&mut p.lang, lang, lang.label());
                }
            });
    });
}

fn appearance_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let themes = Theme::ALL.map(|t| (t, theme_label(t).to_owned()));
    let hint = tr("Light, dark or the desktop's own");
    choices(ui, cx, tr("Appearance"), hint, &mut p.theme, &themes);
    let hint = tr("Scales the text and the controls of the whole window");
    cx.row(ui, tr("Interface size"), hint, |ui| {
        ComboBox::from_id_salt("ui_scale")
            .selected_text(format!("{} %", p.ui_scale))
            .show_ui(ui, |ui| {
                for percent in (SCALE_MIN..=SCALE_MAX).step_by(usize::from(SCALE_STEP)) {
                    ui.selectable_value(&mut p.ui_scale, percent, format!("{percent} %"));
                }
            });
    });
    let hint = tr("Stronger borders and text for low vision");
    flag(ui, cx, tr("High contrast"), hint, &mut p.high_contrast);
    let hint = tr("Turns off the animations of the interface");
    flag(ui, cx, tr("Reduce motion"), hint, &mut p.reduced_motion);
    let hint = tr("The picture that covers the window while Vortia gets ready");
    let label = tr("Show the loading banner");
    flag(ui, cx, label, hint, &mut p.loading_banner);
}

fn files_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs, thumbs: &mut Thumbs) {
    let hint = tr("If it was moved or deleted, Home shows instead");
    let label = tr("Open the last case when Vortia starts");
    flag(ui, cx, label, hint, &mut p.reopen_last);
    let hint = tr("How many cases and studies Home and the File menu list");
    cx.row(ui, tr("Recent cases kept"), hint, |ui| {
        ui.add(DragValue::new(&mut p.recent_limit).range(RECENT_MIN..=RECENT_MAX));
    });
    let recent = p.recent.len();
    let hint = trf("{} on the list", &[&recent]);
    cx.row(ui, tr("Forget the recent cases"), &hint, |ui| {
        if ui
            .add_enabled(recent > 0, egui::Button::new(tr("Clear")))
            .clicked()
        {
            p.recent.clear();
        }
    });
    let hint =
        tr("Home shows the last result or the piece; made in the background and kept on disk");
    let label = tr("Pictures of the recent cases");
    flag(ui, cx, label, hint, &mut p.recent_thumbnails);
    let size = thumbs::size_text(thumbs.cache_bytes());
    let hint = trf("{} on disk; they are made again when needed", &[&size]);
    cx.row(ui, tr("Delete the saved pictures"), &hint, |ui| {
        if ui.button(tr("Delete")).clicked() {
            thumbs.clear();
        }
    });
}

fn view_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let scales = ColourScale::ALL.map(|c| (c, colours_label(c).to_owned()));
    let hint = tr("Viridis and Greys also read in black and white");
    choices(ui, cx, tr("Colour scale"), hint, &mut p.colours, &scales);
    let hint = tr("The colours of the low values go to the high ones");
    let label = tr("Reverse the colour scale");
    flag(ui, cx, label, hint, &mut p.reverse_colours);
    let hint = tr("From the lowest value to the highest");
    cx.row(ui, tr("Preview"), hint, |ui| {
        scale_strip(ui, p.colours, p.reverse_colours);
    });
    let hint = tr("Each view can still show or hide them");
    let label = tr("Draw the cell edges when a mesh opens");
    flag(ui, cx, label, hint, &mut p.cell_edges);
}

fn navigation_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let hint = tr("How far a drag turns a 3-D view");
    speed(ui, cx, tr("Turning speed"), hint, &mut p.orbit_speed);
    let hint = tr("How much a notch of the mouse wheel zooms");
    speed(ui, cx, tr("Wheel zoom speed"), hint, &mut p.zoom_speed);
    let hint = tr("Rolling the wheel forward moves away instead of closer");
    let label = tr("Reverse the wheel zoom");
    flag(ui, cx, label, hint, &mut p.invert_wheel);
}

fn playback_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let speeds: Vec<(u8, String)> = (0_u8..)
        .zip(SPEED_NAMES)
        .map(|(i, name)| (i, name.to_owned()))
        .collect();
    let hint = tr("The speed the runs opened from now on start playing at");
    choices(
        ui,
        cx,
        tr("Playback speed"),
        hint,
        &mut p.play_speed,
        &speeds,
    );
    let hint = tr("The runs opened from now on start over when they reach the end");
    let label = tr("Play in a loop");
    flag(ui, cx, label, hint, &mut p.play_loop);
}

fn units_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let digits = p.digits;
    let sample = |v: f32| crate::fieldview::label_with(digits, v);
    let hint = trf(
        "On the labels of the colour scale: {}, {}, {}.",
        &[&sample(300.567_9), &sample(101_325.0), &sample(0.000_012_5)],
    );
    cx.row(ui, tr("Significant digits"), &hint, |ui| {
        ui.add(DragValue::new(&mut p.digits).range(DIGITS_MIN..=DIGITS_MAX));
    });
    let hint = tr("A case is kept and shown in metres, kilograms, seconds, kelvin and pascals");
    cx.row(ui, tr("Units"), hint, |ui| ui.label("SI"));
}

fn performance_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let available = vortia_fv::available_threads();
    let all = trf("All ({})", &[&available]);
    let hint = tr("Changes how long the next runs take, never their answer");
    cx.row(ui, tr("Threads for a run"), hint, |ui| {
        let text = match p.threads {
            0 => all.clone(),
            n => n.to_string(),
        };
        ComboBox::from_id_salt("threads")
            .selected_text(text)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut p.threads, 0, &all);
                for n in (1..=available.min(64)).map(|n| n as u8) {
                    ui.selectable_value(&mut p.threads, n, n.to_string());
                }
            });
    });
}

fn shortcuts_page(ui: &mut Ui, cx: &Cx) {
    cx.section(ui, tr("Keyboard shortcuts"), |ui| {
        for (keys, what) in SHORTCUTS {
            cx.row(ui, tr(what), "", |ui| {
                ui.label(egui::RichText::new(*keys).monospace());
            });
        }
    });
    ui.add_space(space::SM);
}
