//! The loading banner: Vortia's portrait over a photograph of a wing's tip vortex while the window
//! gets ready.

use eframe::egui::Context;
use nodalia_splash::{Colors, Splash};
use nodalia_theme::{Mode, for_egui::color};

use super::{ACCENT, shell};
use crate::i18n::tr;
use crate::prefs::{self, Prefs, Theme};

const BACKDROP: &[u8] = include_bytes!("../../../../resources/splash/vortia.jpg");
/// Who made the photograph, as the banner prints it.
const CREDIT: &str = "NASA Langley, 1990";

/// The banner in the person's theme and language, or `None` when they switched it off.
pub fn banner(ctx: &Context) -> Option<Splash> {
    let prefs = prefs::default_file()
        .as_deref()
        .map(Prefs::load_from)
        .unwrap_or_default();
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
        .with_backdrop_jpeg(BACKDROP)
        .with_credit(CREDIT);
    let icon = shell::portrait();
    if icon.width > 0 {
        splash = splash.with_icon_rgba(icon.rgba, icon.width, icon.height);
    }
    Some(splash)
}
