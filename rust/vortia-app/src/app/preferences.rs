//! The Preferences window: the modal, the sidebar with its groups and the rows are the suite's own
//! (`nodalia_theme::engineering::preferences`), the same as in Circuito, Ábaco and Forja. Every
//! change applies at once and is kept in the preferences file; nothing here needs a restart.

use eframe::egui::{self, ComboBox, Context, DragValue, Slider, Ui, vec2};
use nodalia_theme::engineering::Look;
use nodalia_theme::engineering::preferences::pictures::{
    contrast, interface_size, motion, theme, theme_system,
};
use nodalia_theme::engineering::preferences::{self as prefs_ui, Cx};
use nodalia_theme::engineering::preferences::{Card, Picture};
use nodalia_theme::thumbs::{self, Thumbs};
use nodalia_theme::{Mode, for_egui, space};

use super::{ACCENT, SHORTCUTS, VortiaApp, palette, theme_label};
use crate::i18n::{Choice, tr, trf};
use crate::player::SPEED_NAMES;
use crate::prefs::{
    ColourScale, DIGITS_MAX, DIGITS_MIN, Prefs, RECENT_MAX, RECENT_MIN, SCALE_MAX, SCALE_MIN,
    SCALE_STEP, SPEED_MAX, SPEED_MIN, Theme,
};

/// The sections, in the order of the suite's Preferences: the interface, then the work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    General,
    Appearance,
    Files,
    Shortcuts,
    Updates,
    Assistant,
    View,
    Navigation,
    Playback,
    Units,
    Performance,
}

impl Section {
    const ALL: [Section; 11] = [
        Section::General,
        Section::Appearance,
        Section::Files,
        Section::Shortcuts,
        Section::Updates,
        Section::Assistant,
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
            Section::Assistant => "assistant",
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
            Section::Assistant => tr("AI assistant"),
            Section::View => tr("View"),
            Section::Navigation => tr("Navigation"),
            Section::Playback => tr("Playback"),
            Section::Units => tr("Units and precision"),
            Section::Performance => tr("Performance"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "globe",
            Section::Appearance => "palette",
            Section::Files => "folder",
            Section::Shortcuts => "keyboard",
            Section::Updates => "refresh",
            Section::View => "view",
            Section::Navigation => "hand",
            Section::Playback => "play",
            Section::Units => "equal",
            Section::Performance => "speed",
            Section::Assistant => "sparkle",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Section::General => tr("The language Vortia speaks."),
            Section::Appearance => tr("How the window looks and how big it is."),
            Section::Files => tr("What opens at start and what Home remembers."),
            Section::Shortcuts => tr("The keys that do things."),
            Section::Updates => tr("How you hear about new versions."),
            Section::View => tr("How fields and meshes are drawn."),
            Section::Navigation => tr("How the mouse and the trackpad move a view."),
            Section::Playback => tr("How a run plays over time."),
            Section::Units => tr("How numbers are written."),
            Section::Performance => tr("How much of the machine a run may use."),
            Section::Assistant => {
                tr("The provider, the permissions and access for other programs.")
            }
        }
    }

    fn group(self) -> &'static str {
        match self {
            Section::General
            | Section::Appearance
            | Section::Files
            | Section::Shortcuts
            | Section::Updates
            | Section::Assistant => tr("Interface"),
            _ => tr("Studies"),
        }
    }

    /// Whether the page has choices to put back as they came.
    fn resets(self) -> bool {
        !matches!(
            self,
            Section::General | Section::Shortcuts | Section::Updates | Section::Assistant
        )
    }

    /// Puts the choices of the page back as they came; what they are about, such as the recent
    /// cases, stays.
    fn reset(self, p: &mut Prefs) {
        let new = Prefs::default();
        match self {
            Section::General | Section::Shortcuts | Section::Updates | Section::Assistant => {}
            Section::Appearance => {
                p.theme = new.theme;
                p.ui_scale = new.ui_scale;
                p.high_contrast = new.high_contrast;
                p.reduced_motion = new.reduced_motion;
                p.loading_banner = new.loading_banner;
            }
            Section::Files => {
                p.reopen_last = new.reopen_last;
                p.recent_limit = new.recent_limit;
                p.recent_thumbnails = new.recent_thumbnails;
            }
            Section::View => {
                p.colours = new.colours;
                p.reverse_colours = new.reverse_colours;
                p.cell_edges = new.cell_edges;
            }
            Section::Navigation => {
                p.orbit_speed = new.orbit_speed;
                p.zoom_speed = new.zoom_speed;
                p.invert_wheel = new.invert_wheel;
            }
            Section::Playback => {
                p.play_speed = new.play_speed;
                p.play_loop = new.play_loop;
            }
            Section::Units => p.digits = new.digits,
            Section::Performance => p.threads = new.threads,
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

mod pictures;

use nodalia_splash::preference::STAYS;

use super::splash;

/// A yes or no row, as the suite's switch.
fn flag(ui: &mut Ui, cx: &Cx, label: &str, hint: &str, value: &mut bool) {
    cx.switch(ui, label, hint, value);
}

/// A setting picked from two pictures, the first for on.
fn two_cards(
    ui: &mut Ui,
    cx: &Cx,
    (label, hint): (&str, &str),
    (yes, yes_picture): (&str, Picture),
    (no, no_picture): (&str, Picture),
    value: &mut bool,
) {
    let cards = [Card::new(yes, yes_picture), Card::new(no, no_picture)];
    if let Some(i) = cx.cards(ui, label, hint, &cards, usize::from(!*value)) {
        *value = i == 0;
    }
}

/// The app's icon, one of three drawings.
fn app_icon_page(ui: &mut Ui, cx: &Cx) {
    if nodalia_app_icon::installed(ui.ctx()) {
        let language = super::splash::language();
        let title = nodalia_app_icon::texts(language).title;
        cx.block(ui, title, |ui| {
            let ink = nodalia_theme::for_egui::color(cx.look().palette.text_primary);
            let font = nodalia_theme::engineering::panel_title();
            ui.add_space(18.0);
            ui.label(egui::RichText::new(title).font(font).color(ink));
            ui.add_space(6.0);
            nodalia_app_icon::preferences(ui, language);
        });
    }
}

/// How long the loading banner stays at least, under its switch on the appearance page.
fn banner_stay(ui: &mut Ui, cx: &Cx, prefs_file: Option<&std::path::Path>, current: &mut u64) {
    let texts = nodalia_splash::texts(splash::language());
    let names: Vec<String> = STAYS.iter().map(|&s| texts.stay_option(s)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let selected = STAYS.iter().position(|s| s == current).unwrap_or(0);
    if let Some(i) = cx.choice(ui, texts.stay, "", &names, selected) {
        splash::choose_stay(prefs_file, current, i);
    }
}

/// A speed in percent of the normal one.
fn speed(ui: &mut Ui, cx: &Cx, label: &str, hint: &str, value: &mut u16) {
    cx.row(ui, label, hint, |ui| {
        ui.add(Slider::new(value, SPEED_MIN..=SPEED_MAX).suffix(" %"));
    });
}

impl VortiaApp {
    /// The window. Returns whether it should close.
    pub(super) fn preferences_window(&mut self, ctx: &Context) -> bool {
        let look = Look::new(palette(ctx)).with_drafting();
        let room = ctx.content_rect().size();
        let before = self.prefs.clone();
        let id = egui::Id::NULL.with("vortia-preferences-state");
        let mut state: prefs_ui::State = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
        if Section::from_key(&state.page).is_none() {
            state.page = self.pref_section.key().to_owned();
        }
        let open = Section::from_key(&state.page).unwrap_or_default();
        let as_it_came = match state.query.is_empty() && open.resets() {
            true => tr("Restore this page"),
            false => "",
        };
        let words = prefs_ui::Window {
            title: tr("Preferences"),
            note: tr("Changes apply at once and are kept for next time."),
            reset: as_it_came,
            close_id: id.with("close"),
            size: vec2(
                (room.x - 60.0).clamp(520.0, 1020.0),
                (room.y - 60.0).clamp(280.0, 720.0),
            ),
        };
        let labels = prefs_ui::Labels {
            search: tr("Search settings"),
            no_match: tr("No setting matches"),
        };
        let pages = Section::ALL.map(|s| {
            prefs_ui::Page::new(s.key(), s.label(), s.group())
                .icon(s.icon())
                .about(s.about())
        });
        let modal = egui::Modal::new(egui::Id::unique("preferences")).frame(prefs_ui::frame(&look));
        let response = modal.show(ctx, |ui| {
            prefs_ui::window(
                ui,
                &look,
                &words,
                &pages,
                &mut state,
                &labels,
                |ui, cx, key| {
                    if let Some(section) = Section::from_key(key) {
                        self.preferences_page(ui, cx, section);
                    }
                },
            )
        });
        if response.inner.reset {
            open.reset(&mut self.prefs);
        }
        self.pref_section = Section::from_key(&state.page).unwrap_or_default();
        ctx.data_mut(|d| d.insert_temp(id, state));
        if self.prefs != before {
            self.prefs_changed(ctx, &before);
        }
        response.inner.closed || response.should_close()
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
            Section::Appearance => {
                cx.section(ui, tr("Theme"), |ui| {
                    appearance_page(ui, cx, p);
                    let file = self.prefs_file.as_deref();
                    banner_stay(ui, cx, file, &mut self.banner_stay);
                });
                app_icon_page(ui, cx);
            }
            Section::Files => cx.section(ui, tr("Cases"), |ui| {
                files_page(ui, cx, p, &mut self.pictures.thumbs);
            }),
            Section::Shortcuts => shortcuts_page(ui, cx),
            Section::Updates => cx.section(ui, tr("Updates"), |ui| self.updates_page(ui, cx)),
            Section::Assistant => self.assistant_preferences(ui, cx),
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
    let system = theme_system(ACCENT);
    let light = theme(Mode::Light, ACCENT);
    let dark = theme(Mode::Dark, ACCENT);
    let drawings: [Picture; 3] = [&system, &light, &dark];
    let cards: Vec<Card> = Theme::ALL
        .iter()
        .zip(drawings)
        .map(|(t, picture)| Card::new(theme_label(*t), picture))
        .collect();
    let selected = Theme::ALL.iter().position(|t| *t == p.theme).unwrap_or(0);
    let hint = tr("Light, dark or the desktop's own");
    if let Some(i) = cx.cards(ui, tr("Appearance"), hint, &cards, selected)
        && let Some(theme) = Theme::ALL.get(i)
    {
        p.theme = *theme;
    }
    let sizes: Vec<u8> = (SCALE_MIN..=SCALE_MAX)
        .step_by(usize::from(SCALE_STEP))
        .collect();
    let drawings: Vec<_> = sizes
        .iter()
        .map(|n| interface_size(f32::from(*n) / 100.0))
        .collect();
    let names: Vec<String> = sizes.iter().map(|n| format!("{n} %")).collect();
    let cards: Vec<Card> = names
        .iter()
        .zip(&drawings)
        .map(|(name, picture)| Card::new(name, picture))
        .collect();
    let selected = sizes
        .iter()
        .position(|n| *n == p.ui_scale)
        .unwrap_or(sizes.len());
    let hint = tr("Scales the text and the controls of the whole window");
    if let Some(i) = cx.cards(ui, tr("Interface size"), hint, &cards, selected)
        && let Some(size) = sizes.get(i)
    {
        p.ui_scale = *size;
    }
    let (high, normal) = (contrast(true), contrast(false));
    two_cards(
        ui,
        cx,
        (
            tr("High contrast"),
            tr("Stronger borders and text for low vision"),
        ),
        (tr("Stronger"), &high),
        (tr("Usual"), &normal),
        &mut p.high_contrast,
    );
    let (still, moving) = (motion(false), motion(true));
    two_cards(
        ui,
        cx,
        (
            tr("Reduce motion"),
            tr("Turns off the animations of the interface"),
        ),
        (tr("Still"), &still),
        (tr("Animated"), &moving),
        &mut p.reduced_motion,
    );
    let hint = tr("The picture that covers the window while Vortia gets ready");
    let label = tr("Show the loading banner");
    flag(ui, cx, label, hint, &mut p.loading_banner);
}

fn files_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs, thumbs: &mut Thumbs) {
    let (last, home) = (pictures::start(true), pictures::start(false));
    two_cards(
        ui,
        cx,
        (
            tr("Open the last case when Vortia starts"),
            tr("If it was moved or deleted, Home shows instead"),
        ),
        (tr("The last case"), &last),
        (tr("Home"), &home),
        &mut p.reopen_last,
    );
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
    let ink = for_egui::color(cx.look().palette.text_primary);
    let shown = (p.colours, p.reverse_colours, p.cell_edges, p.digits);
    cx.preview(ui, 200.0, |painter, rect| {
        pictures::view_preview(painter, rect, shown, ink);
    });
    let drawings: Vec<_> = ColourScale::ALL.map(pictures::scale).into();
    let cards: Vec<Card> = ColourScale::ALL
        .iter()
        .zip(&drawings)
        .map(|(c, picture)| Card::new(colours_label(*c), picture))
        .collect();
    let selected = ColourScale::ALL
        .iter()
        .position(|c| *c == p.colours)
        .unwrap_or(0);
    let hint = tr("Viridis and Greys also read in black and white");
    if let Some(i) = cx.cards(ui, tr("Colour scale"), hint, &cards, selected)
        && let Some(colours) = ColourScale::ALL.get(i)
    {
        p.colours = *colours;
    }
    let hint = tr("The colours of the low values go to the high ones");
    let label = tr("Reverse the colour scale");
    flag(ui, cx, label, hint, &mut p.reverse_colours);
    let (drawn, bare) = (pictures::cell_edges(true), pictures::cell_edges(false));
    two_cards(
        ui,
        cx,
        (
            tr("Draw the cell edges when a mesh opens"),
            tr("Each view can still show or hide them"),
        ),
        (tr("With edges"), &drawn),
        (tr("Without edges"), &bare),
        &mut p.cell_edges,
    );
}

fn navigation_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let hint = tr("How far a drag turns a 3-D view");
    speed(ui, cx, tr("Turning speed"), hint, &mut p.orbit_speed);
    let hint = tr("How much a notch of the mouse wheel zooms");
    speed(ui, cx, tr("Wheel zoom speed"), hint, &mut p.zoom_speed);
    let (away, closer) = (pictures::wheel(false), pictures::wheel(true));
    two_cards(
        ui,
        cx,
        (
            tr("Reverse the wheel zoom"),
            tr("Rolling the wheel forward moves away instead of closer"),
        ),
        (tr("Moves away"), &away),
        (tr("Comes closer"), &closer),
        &mut p.invert_wheel,
    );
}

fn playback_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let hint = tr("The speed the runs opened from now on start playing at");
    let names: Vec<&str> = SPEED_NAMES.to_vec();
    if let Some(i) = cx.choice(
        ui,
        tr("Playback speed"),
        hint,
        &names,
        usize::from(p.play_speed),
    ) {
        p.play_speed = u8::try_from(i).unwrap_or(p.play_speed);
    }
    let (again, once) = (pictures::playback(true), pictures::playback(false));
    two_cards(
        ui,
        cx,
        (
            tr("Play in a loop"),
            tr("The runs opened from now on start over when they reach the end"),
        ),
        (tr("Starts over"), &again),
        (tr("Stops at the end"), &once),
        &mut p.play_loop,
    );
}

fn units_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let digits = p.digits;
    let sample = |v: f32| crate::fieldview::label_with(digits, v);
    let hint = trf(
        "On the labels of the colour scale: {}, {}, {}.",
        &[&sample(300.567_9), &sample(101_325.0), &sample(0.000_012_5)],
    );
    let counts: Vec<u8> = (DIGITS_MIN..=DIGITS_MAX).collect();
    let names: Vec<String> = counts.iter().map(u8::to_string).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let selected = counts.iter().position(|n| *n == p.digits).unwrap_or(0);
    if let Some(i) = cx.choice(ui, tr("Significant digits"), &hint, &names, selected)
        && let Some(count) = counts.get(i)
    {
        p.digits = *count;
    }
    let hint = tr("A case is kept and shown in metres, kilograms, seconds, kelvin and pascals");
    cx.row(ui, tr("Units"), hint, |ui| ui.label("SI"));
}

fn performance_page(ui: &mut Ui, cx: &Cx, p: &mut Prefs) {
    let available = vortia_fv::available_threads();
    let palette = cx.look().palette;
    let (on, off) = (
        for_egui::color(palette.accent_default),
        for_egui::color(palette.control_track),
    );
    let used = usize::from(p.threads);
    cx.preview(ui, 80.0, |painter, rect| {
        pictures::cores(painter, rect.shrink(6.0), available, used, on, off);
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_put_back_alone() {
        let mut p = Prefs {
            digits: DIGITS_MAX,
            threads: 3,
            recent_limit: RECENT_MIN,
            ..Prefs::default()
        };
        let fresh = Prefs::default();
        Section::Units.reset(&mut p);
        assert_eq!((p.digits, p.threads), (fresh.digits, 3));
        Section::Files.reset(&mut p);
        assert_eq!((p.recent_limit, p.threads), (fresh.recent_limit, 3));
        for section in Section::ALL {
            section.reset(&mut p);
        }
        assert_eq!(p, fresh);
    }
}
