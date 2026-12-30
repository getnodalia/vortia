// SPDX-License-Identifier: GPL-3.0-or-later
//! What Vortia opens, by name: the one list the window's drop target, the command line and the
//! desktop file's associations all read, so a file type is never claimed in one place and
//! refused in another.

use std::path::Path;

/// What a path is to Vortia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A case folder (it holds `system/controlDict`).
    Case,
    /// A geometry or mesh file shown on Home.
    Geometry,
    /// A structural model in the plain-text format.
    Structure,
    /// A heat, stress or solids study.
    Study,
    /// Something Vortia does not open.
    Unknown,
}

/// Geometry and mesh extensions, lower case: surfaces, CAD, drawings, Fluent meshes and cases,
/// and Workbench projects. `h5` is the common file format of a Fluent `.cas.h5` or `.msh.h5`.
pub const GEOMETRY: &[&str] = &[
    "stl", "obj", "ply", "gltf", "glb", "step", "stp", "dxf", "h5", "msh", "wbpj",
];

/// Structural model extensions; the first is what Vortia saves, `vstruct` the older one.
pub const STRUCTURE: &[&str] = &["vor", "vstruct"];

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// Says what `path` is. A folder is a case only when it has a `system/controlDict`.
pub fn classify(path: &Path) -> Kind {
    if path.is_dir() {
        return if path.join("system").join("controlDict").is_file() {
            Kind::Case
        } else {
            Kind::Unknown
        };
    }
    match extension(path).as_deref() {
        Some(e) if GEOMETRY.contains(&e) => Kind::Geometry,
        Some(e) if STRUCTURE.contains(&e) => Kind::Structure,
        _ if crate::project::is_study(path) => Kind::Study,
        _ => Kind::Unknown,
    }
}

/// Resolve a selected OpenFOAM dictionary or marker to its case directory.
/// A random file with the same name must not open an unrelated folder.
pub fn selected_path(path: &Path) -> &Path {
    if path.is_file()
        && let Some(parent) = path.parent()
    {
        if path.file_name().is_some_and(|n| n == "controlDict")
            && parent.ends_with("system")
            && let Some(root) = parent.parent()
            && classify(root) == Kind::Case
        {
            return root;
        }
        if extension(path).as_deref() == Some("foam") && classify(parent) == Kind::Case {
            return parent;
        }
    }
    path
}

#[cfg(target_os = "macos")]
pub(crate) fn pick(folder: bool) -> Result<Option<std::path::PathBuf>, ()> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseCancel, NSModalResponseOK, NSOpenPanel};
    let panel = NSOpenPanel::openPanel(MainThreadMarker::new().ok_or(())?);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(!folder);
    panel.setAllowsMultipleSelection(false);
    let response = panel.runModal();
    if response == NSModalResponseOK {
        panel
            .URL()
            .and_then(|u| u.to_file_path())
            .map(Some)
            .ok_or(())
    } else if response == NSModalResponseCancel {
        Ok(None)
    } else {
        Err(())
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn pick(folder: bool) -> Result<Option<std::path::PathBuf>, ()> {
    let mut args = vec!["--file-selection"];
    if folder {
        args.push("--directory");
    }
    for (tool, options) in [
        ("zenity", args),
        (
            "kdialog",
            vec![if folder {
                "--getexistingdirectory"
            } else {
                "--getopenfilename"
            }],
        ),
    ] {
        let Ok(out) = std::process::Command::new(tool).args(options).output() else {
            continue;
        };
        if out.status.success() {
            let name = String::from_utf8(out.stdout).map_err(|_| ())?;
            let path = name.strip_suffix('\n').unwrap_or(&name);
            return if path.is_empty() {
                Ok(None)
            } else {
                Ok(Some(path.into()))
            };
        }
        if out.status.code() == Some(1) && out.stderr.is_empty() {
            return Ok(None);
        }
    }
    Err(())
}

/// Asks where to save, proposing `name`. `Ok(None)` when the person cancels.
#[cfg(target_os = "macos")]
pub(crate) fn pick_save(name: &str) -> Result<Option<std::path::PathBuf>, ()> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseCancel, NSModalResponseOK, NSSavePanel};
    use objc2_foundation::NSString;
    let panel = NSSavePanel::savePanel(MainThreadMarker::new().ok_or(())?);
    panel.setNameFieldStringValue(&NSString::from_str(name));
    let response = panel.runModal();
    if response == NSModalResponseOK {
        panel
            .URL()
            .and_then(|u| u.to_file_path())
            .map(Some)
            .ok_or(())
    } else if response == NSModalResponseCancel {
        Ok(None)
    } else {
        Err(())
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn pick_save(name: &str) -> Result<Option<std::path::PathBuf>, ()> {
    for (tool, args) in [
        (
            "zenity",
            vec![
                "--file-selection".to_owned(),
                "--save".to_owned(),
                format!("--filename={name}"),
            ],
        ),
        (
            "kdialog",
            vec!["--getsavefilename".to_owned(), name.to_owned()],
        ),
    ] {
        let Ok(out) = std::process::Command::new(tool).args(args).output() else {
            continue;
        };
        if out.status.success() {
            let name = String::from_utf8(out.stdout).map_err(|_| ())?;
            let path = name.strip_suffix('\n').unwrap_or(&name);
            return if path.is_empty() {
                Ok(None)
            } else {
                Ok(Some(path.into()))
            };
        }
        if out.status.code() == Some(1) && out.stderr.is_empty() {
            return Ok(None);
        }
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_claimed_extension_is_classified_whatever_its_case() {
        for e in GEOMETRY {
            assert_eq!(
                classify(Path::new(&format!("part.{e}"))),
                Kind::Geometry,
                "{e}"
            );
            assert_eq!(
                classify(Path::new(&format!("PART.{}", e.to_ascii_uppercase()))),
                Kind::Geometry
            );
        }
        for e in STRUCTURE {
            assert_eq!(classify(Path::new(&format!("frame.{e}"))), Kind::Structure);
        }
        assert_eq!(classify(Path::new("notes.txt")), Kind::Unknown);
        assert_eq!(classify(Path::new("no-extension")), Kind::Unknown);
    }

    #[test]
    fn picker_resolves_markers_only_inside_a_case() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("my case.foam");
        let control = dir.path().join("system/controlDict");
        std::fs::write(&marker, "").unwrap();
        assert_eq!(selected_path(&marker), marker);
        std::fs::create_dir(dir.path().join("system")).unwrap();
        std::fs::write(&control, "").unwrap();
        assert_eq!(selected_path(&control), dir.path());
        assert_eq!(selected_path(&marker), dir.path());
        assert_eq!(selected_path(dir.path()), dir.path());
        let project = dir.path().join("demo.wbpj");
        assert_eq!(selected_path(&project), project);
    }

    #[test]
    fn a_folder_is_a_case_only_with_a_control_dict() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(classify(dir.path()), Kind::Unknown);
        std::fs::create_dir(dir.path().join("system")).unwrap();
        std::fs::write(dir.path().join("system").join("controlDict"), "").unwrap();
        assert_eq!(classify(dir.path()), Kind::Case);
    }

    /// The desktop file and the MIME package say what the application opens: every extension
    /// listed here must be reachable through a type the desktop file claims, and the types the
    /// shared database does not know must be defined by the package.
    #[test]
    fn the_desktop_file_claims_exactly_what_the_application_opens() {
        let linux = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/linux");
        let desktop =
            std::fs::read_to_string(linux.join("dev.danielmiguelt.Vortia.desktop")).unwrap();
        let xml = std::fs::read_to_string(linux.join("dev.danielmiguelt.Vortia.xml")).unwrap();
        let claimed: Vec<&str> = desktop
            .lines()
            .find_map(|l| l.strip_prefix("MimeType="))
            .unwrap()
            .split(';')
            .filter(|m| !m.is_empty())
            .collect();
        // (extension, the type that carries it, defined by our package?)
        let carriers: &[(&str, &str, bool)] = &[
            ("stl", "model/stl", false),
            ("obj", "model/obj", false),
            ("ply", "model/x-ply", true),
            ("gltf", "model/gltf+json", false),
            ("glb", "model/gltf-binary", false),
            ("step", "model/step", false),
            ("stp", "model/step", false),
            ("dxf", "image/vnd.dxf", false),
            ("h5", "application/x-fluent-case", true),
            ("msh", "application/x-fluent-mesh", true),
            ("wbpj", "application/x-workbench-project", true),
            ("vor", "application/x-vortia-structure", true),
            ("vstruct", "application/x-vortia-structure", true),
        ];
        for ext in GEOMETRY.iter().chain(STRUCTURE) {
            let Some((_, mime, ours)) = carriers.iter().find(|(e, _, _)| e == ext) else {
                panic!(
                    ".{ext} is opened but no MIME type carries it: add it to this table, the desktop file and the package"
                );
            };
            assert!(
                claimed.contains(mime),
                ".{ext}: the desktop file does not claim {mime}"
            );
            if *ours {
                assert!(
                    xml.contains(&format!("type=\"{mime}\"")),
                    "the package does not define {mime}"
                );
            }
        }
        for (ext, _, _) in carriers {
            assert!(
                GEOMETRY.contains(ext) || STRUCTURE.contains(ext),
                ".{ext} is claimed but the application would not open it"
            );
        }
        // macOS: Info.plist.in names every extension Finder may offer the app for. `h5` stays
        // out of it: on a Mac the extension alone is far too generic to claim.
        let plist = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/macos/Info.plist.in"),
        )
        .unwrap();
        for ext in GEOMETRY.iter().chain(STRUCTURE).filter(|e| **e != "h5") {
            assert!(
                plist.contains(&format!("<string>{ext}</string>")),
                "Info.plist.in does not name .{ext}"
            );
        }
        assert!(
            desktop.contains("Exec=vortia-app %F"),
            "the desktop file passes the files it is given"
        );
        for glob in ["*.ply", "*.msh", "*.cas.h5", "*.wbpj", "*.vor", "*.vstruct"] {
            assert!(
                xml.contains(&format!("pattern=\"{glob}\"")),
                "{glob} is not in the package"
            );
        }
    }
}
