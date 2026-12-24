//! Is a study's record still true? Compares what `study.json` recorded with what is on disk, and
//! marks the results stale (keeping their provenance) when an input changed.

use std::path::{Component, Path};

use serde_json::{Value, json};
use vortia_post::{Sealed, seal};

use crate::run::pt;
use crate::{
    MANIFEST_FILE, Result, SCHEMA, SETTINGS_FILE, StudyError, drawing_path, hash, io_err, storage,
};

/// Whether the results can be taken as describing the current inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Inputs and files are those the record names.
    Current,
    /// The drawing or the settings changed: the results are of an earlier version of the study.
    Stale,
    /// The inputs are the same but a case or export differs from the recorded files.
    Modified,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Stale => "stale",
            State::Modified => "modified",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub state: State,
    /// Why, one line each; empty when current.
    pub reasons: Vec<String>,
}

/// Checks `dir` against its record. A stale or modified verdict is written into `study.json`
/// (the record is sealed again), so the next reader sees it without recomputing. The old results
/// and their inputs stay as they are: stale results are kept, not deleted.
pub fn status(dir: &Path) -> Result<Status> {
    let _lock = storage::lock(dir)?;
    let path = dir.join(MANIFEST_FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| io_err("read", &path, e))?;
    let sealed = Sealed::open(&text)
        .map_err(|e| StudyError(format!("study.json cannot be trusted: {e}")))?;
    if sealed.schema != SCHEMA {
        return Err(StudyError(format!(
            "study.json is a '{}' record, not a study",
            sealed.schema
        )));
    }
    let mut payload = Value::Object(sealed.payload);
    let mut reasons = Vec::new();
    let mut inputs_changed = false;

    let recorded = |p: &Value, key: &str| pt(p, "/inputs")[key].as_str().unwrap_or("").to_owned();
    let drawing = drawing_path(dir)?;
    if hash::file(&drawing)? != recorded(&payload, "drawing_sha256") {
        reasons.push("the drawing changed since the run".to_owned());
        inputs_changed = true;
    }
    if hash::file(&dir.join(SETTINGS_FILE))? != recorded(&payload, "settings_sha256") {
        reasons.push("study-settings.json changed since the run".to_owned());
        inputs_changed = true;
    }
    let mut modified = false;
    for c in pt(&payload, "/cases").as_array().into_iter().flatten() {
        let name = pt(c, "/name").as_str().unwrap_or("");
        let time = pt(c, "/result/time").as_str().unwrap_or("");
        let now = match hash::case(&dir.join("cases").join(name), time) {
            Ok(h) => h,
            Err(_) => {
                reasons.push(format!("case {name}: its files are missing"));
                modified = true;
                continue;
            }
        };
        for (what, was, is) in [
            (
                "mesh",
                pt(c, "/mesh/sha256").as_str().unwrap_or(""),
                &now.mesh,
            ),
            (
                "configuration",
                pt(c, "/configuration_sha256").as_str().unwrap_or(""),
                &now.config,
            ),
            (
                "result",
                pt(c, "/result/sha256").as_str().unwrap_or(""),
                &now.result,
            ),
        ] {
            if was != is {
                reasons.push(format!("case {name}: its {what} changed after the run"));
                modified = true;
            }
        }
    }
    let exports = dir.join("results");
    let results_are_local = exports.symlink_metadata().is_ok_and(|m| m.is_dir());
    for export in pt(&payload, "/exports").as_array().into_iter().flatten() {
        let relative = pt(export, "/file").as_str().unwrap_or("");
        let mut components = Path::new(relative).components();
        let filename = match (components.next(), components.next(), components.next()) {
            (Some(Component::Normal(folder)), Some(Component::Normal(name)), None)
                if folder == "results" =>
            {
                name
            }
            _ => {
                reasons.push(format!("invalid export path: {relative}"));
                modified = true;
                continue;
            }
        };
        let file = exports.join(filename);
        let recorded = pt(export, "/sha256").as_str().unwrap_or("");
        let actual = (results_are_local && file.symlink_metadata().is_ok_and(|m| m.is_file()))
            .then(|| hash::file(&file).ok())
            .flatten();
        if actual.as_deref() != Some(recorded) {
            reasons.push(format!(
                "export {relative}: missing or changed after the run"
            ));
            modified = true;
        }
    }
    let state = if inputs_changed {
        State::Stale
    } else if modified {
        State::Modified
    } else {
        State::Current
    };
    let state_changed = pt(&payload, "/state").as_str() != Some(state.word());
    let reasons_changed =
        state != State::Current && pt(&payload, "/state_reasons") != &json!(reasons);
    if state_changed || reasons_changed {
        if let Some(map) = payload.as_object_mut() {
            map.insert("state".into(), json!(state.word()));
            map.insert("state_reasons".into(), json!(reasons));
        }
        std::fs::write(&path, seal(SCHEMA, payload) + "\n")
            .map_err(|e| io_err("write", &path, e))?;
    }
    Ok(Status { state, reasons })
}
