//! Serialize study updates and publish a complete set of outputs.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use crate::{MANIFEST_FILE, Result, SETTINGS_FILE, StudyError, io_err};

const OUTPUTS: [&str; 3] = ["cases", "results", MANIFEST_FILE];

pub(crate) fn lock(dir: &Path) -> Result<File> {
    let settings = dir.join(SETTINGS_FILE);
    if !settings.is_file() {
        return Err(StudyError(format!(
            "{} is missing the study settings file {SETTINGS_FILE}",
            dir.display()
        )));
    }
    let path = dir.join(".vortia.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| io_err("open", &path, e))?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => StudyError("this study is already in use".into()),
        TryLockError::Error(e) => io_err("lock", &path, e),
    })?;
    Ok(file)
}

pub(crate) fn publish(study: &Path, staged: &Path, archive: Option<&Path>) -> Result<()> {
    let backup = staged.join("previous");
    fs::create_dir(&backup).map_err(|e| io_err("create", &backup, e))?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut move_item = |from: PathBuf, to: PathBuf| -> Result<()> {
        fs::rename(&from, &to).map_err(|e| io_err("move", &from, e))?;
        moved.push((from, to));
        Ok(())
    };

    let result = (|| {
        for name in OUTPUTS {
            let from = study.join(name);
            if from.exists() {
                move_item(from, backup.join(name))?;
            }
        }
        for name in OUTPUTS {
            move_item(staged.join(name), study.join(name))?;
        }
        if let Some(target) = archive {
            // Reserve the destination so an earlier archive cannot be replaced.
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| io_err("create", parent, e))?;
            }
            fs::create_dir(target).map_err(|e| io_err("create", target, e))?;
            if let Err(e) = move_item(backup, target.to_owned()) {
                let _ = fs::remove_dir(target);
                return Err(e);
            }
        }
        Ok(())
    })();

    if let Err(error) = result {
        let failures: Vec<_> = moved
            .into_iter()
            .rev()
            .filter_map(|(from, to)| {
                fs::rename(&to, &from)
                    .err()
                    .map(|e| io_err("restore", &to, e).to_string())
            })
            .collect();
        if failures.is_empty() {
            return Err(error);
        }
        return Err(StudyError(format!("{error}; {}", failures.join("; "))));
    }
    Ok(())
}
