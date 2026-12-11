//! SHA-256 of files and of whole folders, so a result can name exactly what made it.

use std::fs;
use std::path::{Path, PathBuf};

use vortia_post::sha256_hex;

use crate::{Result, StudyError};

fn io(path: &Path, e: std::io::Error) -> StudyError {
    StudyError(format!("cannot read {}: {e}", path.display()))
}

/// The SHA-256 of one file.
pub fn file(path: &Path) -> Result<String> {
    Ok(sha256_hex(&fs::read(path).map_err(|e| io(path, e))?))
}

fn collect(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>, depth: usize) -> Result<()> {
    if depth > 8 {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| io(dir, e))?
        .filter_map(std::result::Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let path = entry.path();
        if path.is_dir() {
            collect(&path, &rel, out, depth + 1)?;
        } else {
            out.push((rel, path));
        }
    }
    Ok(())
}

/// The SHA-256 of the files under `root` that `keep` accepts (by their path relative to `root`),
/// taken in path order together with their names, so a renamed or missing file changes it.
pub fn tree(root: &Path, keep: &dyn Fn(&str) -> bool) -> Result<String> {
    let mut files = Vec::new();
    collect(root, "", &mut files, 0)?;
    let mut buffer = Vec::new();
    for (rel, path) in files.into_iter().filter(|(rel, _)| keep(rel)) {
        let bytes = fs::read(&path).map_err(|e| io(&path, e))?;
        buffer.extend_from_slice(rel.as_bytes());
        buffer.push(0);
        buffer.extend_from_slice(bytes.len().to_string().as_bytes());
        buffer.push(0);
        buffer.extend_from_slice(&bytes);
    }
    Ok(sha256_hex(&buffer))
}

/// The three digests a case is known by: its mesh, its configuration (everything the solver reads
/// besides the mesh) and the result it wrote at `time`.
pub struct CaseHashes {
    pub mesh: String,
    pub config: String,
    pub result: String,
}

pub fn case(dir: &Path, time: &str) -> Result<CaseHashes> {
    let mesh = tree(dir, &|r| r.starts_with("constant/polyMesh/"))?;
    let config = tree(dir, &|r| {
        r.starts_with("system/")
            || r.starts_with("0/")
            || (r.starts_with("constant/") && !r.starts_with("constant/polyMesh/"))
    })?;
    let prefix = format!("{time}/");
    let result = tree(dir, &|r| r.starts_with(&prefix))?;
    Ok(CaseHashes {
        mesh,
        config,
        result,
    })
}
