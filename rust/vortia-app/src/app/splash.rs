//! The loading banner: Vortia's icon over a photograph of a wing's tip vortex while the window
//! gets ready.

use std::path::Path;

use eframe::egui::Context;
use nodalia_splash::{Colors, Splash, preference};
use nodalia_theme::{Mode, for_egui::color};

use super::{ACCENT, shell};
use crate::i18n::{self, Lang, tr};
use crate::prefs::{self, Prefs, Theme};

const BACKDROP: &[u8] = include_bytes!("../../../../resources/splash/vortia.jpg");
/// Who made the photograph, as the banner prints it.
const CREDIT: &str = "NASA Langley, 1990";

/// The language code the banner's own texts are asked in.
pub fn language() -> &'static str {
    match i18n::current() {
        Lang::En => "en",
        Lang::Es => "es",
    }
}

/// How long the banner stays at least, as saved beside the preferences file.
pub fn stay(prefs_file: Option<&Path>) -> u64 {
    preference::stay(prefs_file.and_then(Path::parent))
}

/// Saves how long the banner stays, chosen by its place in [`preference::STAYS`]. A folder that
/// cannot be written leaves the choice for this run only, like every other preference.
pub fn choose_stay(prefs_file: Option<&Path>, current: &mut u64, index: usize) {
    let Some(&seconds) = preference::STAYS.get(index) else {
        return;
    };
    *current = seconds;
    if let Some(dir) = prefs_file.and_then(Path::parent) {
        let _ = preference::set_stay(dir, seconds);
    }
}

/// The banner in the person's theme and language, or `None` when they switched it off.
pub fn banner(ctx: &Context) -> Option<Splash> {
    let file = prefs::default_file();
    let prefs = file.as_deref().map(Prefs::load_from).unwrap_or_default();
    if !prefs.loading_banner {
        return None;
    }
    crate::i18n::apply(prefs.lang);
    let mode = match prefs.theme {
        Theme::System if ctx.theme() == eframe::egui::Theme::Light => Mode::Light,
        Theme::Light => Mode::Light,
        Theme::System | Theme::Dark => Mode::Dark,
    };
    let p = mode.palette_with(ACCENT);
    let colors = Colors::new(
        color(p.surface_window),
        color(p.surface_panel),
        color(p.text_primary),
        color(p.text_secondary),
        color(p.accent_default),
        color(p.control_track),
    );
    let mut splash = Splash::new("Vortia", env!("CARGO_PKG_VERSION"), colors)
        .with_status(tr("Starting…"))
        // The minimum time, and after two starts that never finished, the offer to open with the
        // default settings (a copy of the person's is kept).
        .with_home(
            file.as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
            &["rust-app.conf"],
            language(),
        )
        .with_backdrop_jpeg(BACKDROP)
        .with_credit(CREDIT);
    let icon = shell::app_icon().picture(256);
    if icon.width > 0 {
        splash = splash.with_icon_rgba(icon.rgba, icon.width, icon.height);
    }
    Some(splash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_the_banner_stays_is_saved_beside_the_preferences() {
        let dir = std::env::temp_dir().join(format!("vortia-stay-{}", std::process::id()));
        let file = dir.join("rust-app.conf");
        let mut current = 0;
        choose_stay(Some(&file), &mut current, 3);
        assert_eq!((current, stay(Some(&file))), (3, 3));
        // A place outside the list changes nothing.
        choose_stay(Some(&file), &mut current, 99);
        assert_eq!((current, stay(Some(&file))), (3, 3));
        let _ = std::fs::remove_dir_all(dir);
    }
}
