//! Vortia, the desktop app of the Rust engine.

// A window, not a console: on Windows the app starts without a terminal behind it.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::indexing_slicing
)]

use std::path::PathBuf;
use vortia_app::app::{self, TabName, VortiaApp};

fn main() -> eframe::Result {
    // Files the file manager opens with Vortia: a second launch that only names files hands them to
    // the running window, and on macOS Finder's open-documents event reaches it too.
    let opener = match nodalia_open::Config::new("dev.danielmiguelt.Vortia")
        .start(std::env::args_os().skip(1))
    {
        nodalia_open::Launch::Forwarded => return Ok(()),
        nodalia_open::Launch::Run(opener) => opener,
    };
    let options = eframe::NativeOptions {
        viewport: app::viewport(),
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Vortia",
        options,
        Box::new(|cc| {
            // `vortia-app CASE [--run] [--mesh] [--field NAME [--slice AXIS FRACTION] [--solid]] [--results] [--conditions] [--numerics] [--schemes] [--settings] [--fluid] [--turbulence] [--viscosity] [--new [KIND]] [--new-sketch] [--tools [ID]] [--structures [EXAMPLE] [--view loads|axial|shear|moment|deflection]] [--preferences [SECTION]]`: open a case,
            // start it at once, or show its mesh (coloured with a field), conditions or settings.
            let mut args: Vec<_> = std::env::args_os().skip(1).collect();
            let case = if args
                .first()
                .is_some_and(|a| !a.to_string_lossy().starts_with("--"))
            {
                Some(args.remove(0))
            } else {
                None
            };
            let flags = args;
            let has = |flag: &str| flags.iter().any(|a| a == flag);
            let mut app = VortiaApp::new(&cc.egui_ctx, case, has("--run"));
            let wake = cc.egui_ctx.clone();
            opener.set_wake(move || wake.request_repaint());
            app.set_incoming(move || opener.take_files());
            app.check_updates_at_start();
            if let Some(at) = flags.iter().position(|a| a == "--stl")
                && let Some(file) = flags.get(at + 1)
            {
                app.show_stl(&cc.egui_ctx, PathBuf::from(file));
            } else if let Some(at) = flags.iter().position(|a| a == "--preferences") {
                let section = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_preferences(section.as_deref().unwrap_or("general"));
            } else if let Some(at) = flags.iter().position(|a| a == "--tools") {
                let id = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_tools(id.as_deref().filter(|s| !s.starts_with("--")).unwrap_or(""));
            } else if let Some(at) = flags.iter().position(|a| a == "--structures") {
                let id = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_structures(id.as_deref().filter(|s| !s.starts_with("--")).unwrap_or(""));
                if let Some(view) = flags
                    .iter()
                    .position(|a| a == "--view")
                    .and_then(|v| flags.get(v + 1))
                {
                    app.show_structures_view(&view.to_string_lossy());
                }
            } else if let Some(at) = flags.iter().position(|a| a == "--heat") {
                let id = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_heat(id.as_deref().filter(|s| !s.starts_with("--")).unwrap_or(""));
            } else if let Some(at) = flags.iter().position(|a| a == "--stress") {
                let id = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_stress(id.as_deref().filter(|s| !s.starts_with("--")).unwrap_or(""));
            } else if let Some(at) = flags.iter().position(|a| a == "--solids") {
                let id = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_solids(id.as_deref().filter(|s| !s.starts_with("--")).unwrap_or(""));
            } else if has("--report") {
                app.show_report();
            } else if let Some(at) = flags.iter().position(|a| a == "--new") {
                let key = flags.get(at + 1).map(|s| s.to_string_lossy().into_owned());
                app.show_new(key.as_deref().unwrap_or("gallery"));
            } else if has("--new-sketch") {
                app.show_new_sketch();
            } else if let Some(at) = flags.iter().position(|a| a == "--field")
                && let Some(field) = flags.get(at + 1)
            {
                app.show_mesh_field(&field.to_string_lossy());
                if let Some(at) = flags.iter().position(|a| a == "--slice") {
                    let axis = flags
                        .get(at + 1)
                        .and_then(|a| a.to_string_lossy().parse().ok())
                        .unwrap_or(1);
                    let place = flags
                        .get(at + 2)
                        .and_then(|a| a.to_string_lossy().parse().ok())
                        .unwrap_or(0.5);
                    app.show_slice(axis, place);
                }
                if has("--solid") {
                    app.show_solid();
                }
            } else if has("--mesh") {
                app.show_mesh();
            } else if has("--results") {
                app.show_tab(TabName::Results);
            } else if has("--conditions") {
                app.show_tab(TabName::Conditions);
            } else if has("--numerics") {
                app.show_tab(TabName::Numerics);
            } else if has("--schemes") {
                app.show_tab(TabName::Schemes);
            } else if has("--settings") {
                app.show_tab(TabName::Settings);
            } else if has("--fluid") {
                app.show_tab(TabName::Fluid);
            } else if has("--turbulence") {
                app.show_tab(TabName::Turbulence);
            } else if has("--viscosity") {
                app.show_tab(TabName::Transport);
            }
            Ok(Box::new(app))
        }),
    )
}
