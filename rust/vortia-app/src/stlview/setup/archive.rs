//! Preserve Workbench inputs as inert files, independent of the native solver.
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

fn verified_copy(src: &Path, dst: &Path, depth: usize) -> io::Result<()> {
    let kind = fs::symlink_metadata(src)?.file_type();
    if depth > 64 || !(kind.is_dir() || kind.is_file()) {
        return Err(io::Error::other(format!(
            "Cannot archive link, special file or deep path: {}",
            src.display()
        )));
    }
    if kind.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            verified_copy(&entry.path(), &dst.join(entry.file_name()), depth + 1)?;
        }
        return Ok(());
    }
    let mut input = File::open(src)?;
    let mut output = File::create_new(dst)?;
    let length = io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    drop(output);
    let mut original = File::open(src)?;
    let mut copy = File::open(dst)?;
    let mut left = vec![0; 65536];
    let mut right = vec![0; 65536];
    let mut total = 0;
    loop {
        let n = original.read(&mut left)?;
        if n == 0 {
            break;
        }
        let invalid = || io::Error::other("Invalid backup block size");
        let expected = left.get(..n).ok_or_else(invalid)?;
        let actual = right.get_mut(..n).ok_or_else(invalid)?;
        copy.read_exact(actual)?;
        if expected != actual {
            return Err(io::Error::other("Source changed during backup"));
        }
        total += n as u64;
    }
    if total != length || copy.metadata()?.len() != length {
        return Err(io::Error::other("Backup size mismatch"));
    }
    Ok(())
}

pub(super) fn snapshot(project: &Path, destination: &Path) -> io::Result<()> {
    let mut stem = project
        .file_stem()
        .ok_or_else(|| io::Error::other("Missing project name"))?
        .to_os_string();
    stem.push("_files");
    let folder = project.with_file_name(&stem);
    if !fs::symlink_metadata(&folder)?.is_dir() || !fs::symlink_metadata(project)?.is_file() {
        return Err(io::Error::other(
            "Expected a Workbench file and its companion directory",
        ));
    }
    if destination
        .canonicalize()?
        .starts_with(folder.canonicalize()?)
    {
        return Err(io::Error::other(
            "Choose a destination outside the Workbench source directory",
        ));
    }
    let name = project
        .file_name()
        .ok_or_else(|| io::Error::other("Missing project filename"))?;
    verified_copy(project, &destination.join(name), 0)?;
    verified_copy(&folder, &destination.join(stem), 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_keeps_binary_data_without_copying_siblings() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let p = root.join("Canal.01.wbpj");
        let files = root.join("Canal.01_files/dp0");
        fs::create_dir_all(&files)?;
        fs::write(&p, b"index")?;
        fs::write(root.join("private"), b"unrelated")?;
        let bytes = vec![137; 100_003];
        fs::write(files.join("run.dat.h5"), &bytes)?;
        let out = tempfile::tempdir()?;
        snapshot(&p, out.path())?;
        assert_eq!(
            fs::read(out.path().join("Canal.01_files/dp0/run.dat.h5"))?,
            bytes
        );
        assert_eq!(fs::read(out.path().join("Canal.01.wbpj"))?, b"index");
        assert!(!out.path().join("private").exists());
        assert!(snapshot(&p, &files).is_err());
        assert!(snapshot(&p, out.path()).is_err());
        Ok(())
    }
    #[cfg(unix)]
    #[test]
    fn archive_rejects_external_links() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let p = root.path().join("X.wbpj");
        fs::write(&p, b"project")?;
        let folder = root.path().join("X_files");
        fs::create_dir(&folder)?;
        std::os::unix::fs::symlink(&p, folder.join("linked"))?;
        let out = tempfile::tempdir()?;
        assert!(snapshot(&p, out.path()).is_err());
        Ok(())
    }
}
