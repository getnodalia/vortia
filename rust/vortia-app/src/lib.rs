//! The desktop app of Vortia.
//!
//! Everything that is not drawing lives here and is tested without a window: the
//! preferences, the recent cases, and the run of the engine on a thread. `main` and
//! [`app`] only turn that state into egui widgets in the Nodalia Design Language.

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

pub mod app;
pub mod cad_command;
pub mod cad_icons;
pub mod casefs;
pub mod conditions;
pub mod controldict;
pub mod convergence;
pub mod drawn_plate;
pub mod edgepick;
pub mod engine_es;
pub mod facepaint;
pub mod fieldview;
pub mod flowlines;
pub mod gestures;
#[cfg(target_os = "linux")]
pub mod globalmenu;
pub mod heat;
pub mod heat_es;
pub mod i18n;
pub mod numerics;
pub mod openfile;
pub mod picture;
pub mod player;
pub mod prefs;
pub mod project;
pub mod region_editor;
pub mod report;
pub mod residuals;
pub mod response;
pub mod section;
pub mod seismic;
pub mod seismic_es;
pub mod session;
pub mod sketch_editor;
pub mod solids;
pub mod solids_es;
pub mod space3d;
pub mod stage;
pub mod stlview;
pub mod stress;
pub mod stress_es;
pub mod structures;
pub mod structures_edit;
pub mod structures_es;
pub mod structures_gen;
pub mod summary;
pub mod surface;
pub mod toolbox;
pub mod toolbox_es;
pub mod viewer;
pub mod worker;
