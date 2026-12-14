//! A geometry file on Home: an STL, a Fluent case or mesh (`.cas.h5`, `.msh.h5`, `.msh`), or
//! an ANSYS Workbench project (`.wbpj`) that holds one, read on a thread, what it is, and the
//! surface to turn around with the mouse.

mod setup;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use vortia_cad::dxf::{self, Drawing, Outline};
use vortia_mesh::stl::Summary;

use crate::app::grouped;
use crate::i18n::{tr, trf};
use crate::surface::Surface;
use crate::viewer::{Source, Viewer};

/// What is said about a file.
pub enum About {
    /// An STL: its size and whether it is closed.
    Stl(Summary),
    /// A Fluent case: its mesh, as sentences.
    Case(Vec<String>),
}

/// A DXF drawing: flat, so it is looked at as a drawing and not turned about.
pub struct Flat {
    pub drawing: Drawing,
    /// What it is, as sentences: how many outlines, how big, which layers, what was left out.
    pub lines: Vec<String>,
}

/// What a read gives back.
enum Read {
    Index(ProjectIndex),
    Solid(Box<(About, Surface)>),
    Flat(Box<Flat>),
}

/// What a successful read leaves.
pub struct Loaded {
    pub about: About,
    pub viewer: Viewer,
}

enum State {
    Reading(Receiver<Result<Read, String>>),
    Ready(Box<Loaded>),
    Drawing(Box<Flat>),
    Failed(String),
}

/// One geometry file, from the first byte read to the picture.
pub struct ProjectIndex {
    pub entries: Vec<(PathBuf, String, bool)>,
    pub selected: Option<usize>,
    pub missing: usize,
    pub data: usize,
    pub fields: Vec<vortia_mesh::cff::SavedFields>,
    pub saved: Option<(usize, String)>,
    pub filter: String,
    exporting: Option<Receiver<Result<PathBuf, String>>>,
    pub export_note: Option<Result<PathBuf, String>>,
}

impl ProjectIndex {
    pub fn exporting(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.exporting else {
            return false;
        };
        self.export_note = Some(match rx.try_recv() {
            Ok(note) => note,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => Err(std::io::ErrorKind::Interrupted.to_string()),
        });
        self.exporting = None;
        false
    }

    fn from_data(path: &Path) -> Result<Self, String> {
        let field = vortia_mesh::cff::SavedFields::inspect(path).map_err(|e| e.to_string())?;
        let parent = path.parent().unwrap_or(Path::new(""));
        let folder = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        // Match actual directory entries, never resolve the path recorded by Fluent.
        let mut found = None;
        for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let case = parent.join(entry.file_name());
            if !field.matches(&case) || !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                continue;
            }
            if found.replace(case).is_some() {
                return Err(tr("Multiple matching Fluent cases in this folder.").into());
            }
        }
        let case = found.ok_or_else(|| {
            trf(
                "Place the matching case '{}' beside the data file.",
                &[&field.case_name],
            )
        })?;
        let label = case
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            entries: vec![(case, label, true)],
            selected: Some(0),
            missing: 0,
            data: 1,
            saved: field.names.first().map(|name| (0, name.clone())),
            fields: vec![field],
            filter: String::new(),
            exporting: None,
            export_note: None,
        })
    }

    fn new(project: &vortia_mesh::workbench::Project) -> Self {
        use vortia_mesh::workbench::Kind;
        let mut entries = Vec::new();
        let mut missing = 0;
        let mut data = 0;
        let mut fields = Vec::new();
        let mut selected = None;
        let default = project.fluent_file().map(|f| &f.path);
        for f in project.fluent_files() {
            let present = f.exists();
            if !present {
                missing += 1;
            }
            if f.kind == Kind::Data {
                if present {
                    data += 1;
                    if let Ok(meta) = vortia_mesh::cff::SavedFields::inspect(&f.path) {
                        fields.push(meta);
                    }
                }
                continue;
            }
            if default == Some(&f.path) {
                selected = Some(entries.len());
            }
            let label = f
                .path
                .strip_prefix(&project.files_dir)
                .unwrap_or(&f.path)
                .display()
                .to_string();
            entries.push((f.path.clone(), label, present));
        }
        Self {
            entries,
            selected,
            missing,
            data,
            fields,
            saved: None,
            filter: String::new(),
            exporting: None,
            export_note: None,
        }
    }
}

pub struct StlView {
    setup: Option<setup::Setup>,
    pub project: Option<ProjectIndex>,
    pub path: PathBuf,
    state: State,
    source: Source,
}

pub fn is_data(path: &Path) -> bool {
    has_extension(path, "h5")
        && path
            .file_stem()
            .is_some_and(|s| has_extension(Path::new(s), "dat"))
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// Whether a path is a Fluent case or mesh in the common file format.
fn is_case(path: &Path) -> bool {
    has_extension(path, "h5")
}

/// Reads a Fluent case or mesh: the common file format, or a traditional ASCII `.msh`.
fn fluent_mesh(path: &Path) -> Result<vortia_foamfile::RawPolyMesh, String> {
    scaled_mesh(path, 1.0, None)
}

fn scaled_mesh(
    path: &Path,
    scale: f64,
    thickness: Option<f64>,
) -> Result<vortia_foamfile::RawPolyMesh, String> {
    let options = vortia_mesh::fluent::Options {
        scale,
        thickness,
        ..Default::default()
    };
    if is_case(path) {
        return vortia_mesh::cff::cff_to_foam(path, options).map_err(|e| e.to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    vortia_mesh::fluent::from_bytes(&bytes, options).map_err(|e| e.to_string())
}

fn missing_project(project: &vortia_mesh::workbench::Project) -> String {
    let expected: Vec<&str> = project.fluent_files().map(|f| f.name.as_str()).collect();
    let folder = project
        .files_dir
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    if expected.is_empty() {
        trf(
            "The Workbench project '{}' has no Fluent case or mesh.",
            &[&project.name],
        )
    } else if project.files_dir.is_dir() {
        trf(
            "None of the Fluent files of the Workbench project is in '{}': {}.",
            &[&folder, &expected.join(", ")],
        )
    } else {
        trf(
            "A .wbpj holds no mesh or case: they are in the folder '{}', which must be next to it. Copy the whole project (or archive it from Workbench as a .wbpz). It lists {}.",
            &[&folder, &expected.join(", ")],
        )
    }
}

/// The Fluent file of a Workbench project, and what is said about the project first.
fn workbench(path: &Path) -> Result<(PathBuf, Vec<String>), String> {
    use vortia_mesh::workbench::Project;
    let project = Project::read(path).map_err(|e| e.to_string())?;
    let file = project
        .fluent_file()
        .ok_or_else(|| missing_project(&project))?;
    let mut lines = vec![trf(
        "Workbench project '{}': {}",
        &[&project.name, &file.name],
    )];
    if let Some(results) = project.results() {
        lines.push(trf("Archived data file · {}", &[&results.name]));
    }
    Ok((file.path.clone(), lines))
}

/// What a Fluent case holds, as sentences.
fn case_lines(mesh: &vortia_foamfile::RawPolyMesh, surface: &Surface) -> Vec<String> {
    let mut lines = vec![trf(
        "Cells {}  ·  Faces {}  ·  Points {}",
        &[
            &grouped(surface.cells),
            &grouped(mesh.faces.len()),
            &grouped(mesh.points.len()),
        ],
    )];
    let patches: Vec<String> = mesh
        .patches
        .iter()
        .map(|p| format!("{} ({})", p.name, grouped(p.n_faces)))
        .collect();
    if !patches.is_empty() {
        lines.push(trf("Boundaries: {}", &[&patches.join(", ")]));
    }
    lines
}

/// Reads and measures a file; the error is a sentence for the user.
pub fn load(path: &Path) -> Result<(About, Surface), String> {
    let (fluent, mut lines) = if has_extension(path, "wbpj") {
        let (file, lines) = workbench(path)?;
        (Some(file), lines)
    } else if is_case(path) || has_extension(path, "msh") {
        (Some(path.to_path_buf()), Vec::new())
    } else {
        (None, Vec::new())
    };
    if let Some(file) = fluent {
        let mesh = fluent_mesh(&file)?;
        let surface = Surface::from_mesh(&mesh);
        lines.extend(case_lines(&mesh, &surface));
        return Ok((About::Case(lines), surface));
    }
    let stl = vortia_cad::load(path).map_err(|e| e.to_string())?;
    let name = path
        .file_stem()
        .map_or_else(|| "STL".to_owned(), |n| n.to_string_lossy().into_owned());
    Ok((About::Stl(stl.summary()), Surface::from_stl(&name, &stl)))
}

/// Reads a DXF drawing and says what is in it.
fn drawing(path: &Path) -> Result<Flat, String> {
    let drawing = dxf::read(path).map_err(|e| e.to_string())?;
    let mut lines = vec![trf(
        "{} closed outlines",
        &[&grouped(drawing.outlines.len())],
    )];
    if let Some((lo, hi)) = drawing.bounds() {
        lines.push(trf(
            "Size {} × {} mm",
            &[
                &format!("{:.2}", hi.0 - lo.0),
                &format!("{:.2}", hi.1 - lo.1),
            ],
        ));
    }
    let mut layers: Vec<&str> = drawing
        .outlines
        .iter()
        .flat_map(|outline| match outline {
            Outline::Circle { layer, .. } => vec![layer.as_str()],
            Outline::Loop(edges) => edges.iter().map(|e| e.layer.as_str()).collect(),
        })
        .collect();
    layers.sort_unstable();
    layers.dedup();
    if layers.len() > 1 {
        lines.push(trf("Layers: {}", &[&layers.join(", ")]));
    }
    lines.extend(drawing.notes.iter().cloned());
    Ok(Flat { drawing, lines })
}

fn fluent_preview(path: &Path) -> Result<Read, String> {
    let mesh = fluent_mesh(path)?;
    let surface = Surface::from_mesh(&mesh);
    Ok(Read::Solid(Box::new((
        About::Case(case_lines(&mesh, &surface)),
        surface,
    ))))
}

/// Reads a geometry file of any kind.
fn read(path: &Path) -> Result<Read, String> {
    if has_extension(path, "dxf") {
        drawing(path).map(|flat| Read::Flat(Box::new(flat)))
    } else {
        load(path).map(|solid| Read::Solid(Box::new(solid)))
    }
}

impl StlView {
    /// Starts reading `path`; `wake` is called when it is done.
    pub fn open(path: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        let state = Self::start(path.clone(), false, wake);
        Self {
            path,
            state,
            project: None,
            setup: None,
            source: Source::default(),
        }
    }
    fn start(file: PathBuf, mesh_only: bool, wake: impl Fn() + Send + 'static) -> State {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("vortia-stl".into())
            .spawn(move || {
                let read = std::panic::catch_unwind(|| {
                    if mesh_only {
                        return fluent_preview(&file);
                    }
                    if is_data(&file) {
                        let index = ProjectIndex::from_data(&file)?;
                        let case = index
                            .entries
                            .first()
                            .ok_or_else(|| tr("The file could not be read.").to_owned())?
                            .0
                            .clone();
                        let _ = tx.send(Ok(Read::Index(index)));
                        return fluent_preview(&case);
                    }
                    if has_extension(&file, "wbpj") {
                        let project = vortia_mesh::workbench::Project::read(&file)
                            .map_err(|e| e.to_string())?;
                        let index = ProjectIndex::new(&project);
                        let first = index
                            .selected
                            .and_then(|i| index.entries.get(i))
                            .map(|e| e.0.clone());
                        let _ = tx.send(Ok(Read::Index(index)));
                        return match first {
                            Some(path) => fluent_preview(&path),
                            None => Err(missing_project(&project)),
                        };
                    }
                    read(&file)
                })
                .unwrap_or_else(|_| Err(tr("The file could not be read.").to_owned()));
                let _ = tx.send(read);
                wake();
            });
        match spawned {
            Ok(_) => State::Reading(rx),
            Err(_) => State::Failed(tr("The file could not be read.").to_owned()),
        }
    }

    pub fn select(&mut self, i: usize, wake: impl Fn() + Send + 'static) {
        if self.reading() {
            return;
        }
        let Some(index) = &mut self.project else {
            return;
        };
        let Some((file, _, true)) = index.entries.get(i) else {
            return;
        };
        self.setup = None;
        index.selected = Some(i);
        index.saved = None;
        self.source = Source::default();
        self.state = Self::start(file.clone(), true, wake);
    }

    pub fn export_saved(&mut self, ctx: &eframe::egui::Context, all: bool) {
        let Some(index) = &mut self.project else {
            return;
        };
        let State::Ready(loaded) = &self.state else {
            return;
        };
        let Some((case, _, true)) = index.selected.and_then(|i| index.entries.get(i)) else {
            return;
        };
        let Some((i, name)) = &index.saved else {
            return;
        };
        let Some(meta) = index.fields.get(*i) else {
            return;
        };
        if index.exporting.is_some() {
            return;
        }
        let cells = loaded.viewer.surface().cells;
        let (case, meta, name) = (case.clone(), meta.clone(), name.clone());
        let (tx, rx) = channel();
        index.exporting = Some(rx);
        index.export_note = None;
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let suffix = if all { "archived" } else { &name };
            let path = meta.path.with_extension(format!("{suffix}.csv"));
            let result = if all {
                meta.export_table(&case, &path)
            } else {
                meta.export_csv(&case, &name, cells, &path)
            }
            .map(|()| path.clone())
            .map_err(|e| format!("{} · {e}", path.display()));
            let _ = tx.send(result);
            repaint.request_repaint();
        });
    }

    pub fn apply_result(&mut self, ctx: &eframe::egui::Context) {
        let Some(index) = &self.project else { return };
        let Some((case, _, true)) = index.selected.and_then(|i| index.entries.get(i)) else {
            return;
        };
        if let State::Ready(loaded) = &mut self.state {
            let item = index.saved.as_ref().and_then(|(i, name)| {
                index
                    .fields
                    .get(*i)
                    .map(|meta| (case.clone(), meta.clone(), name.clone()))
            });
            loaded.viewer.saved_field(item, ctx);
        }
    }

    /// Takes in a finished read.
    pub fn poll(&mut self) {
        let State::Reading(rx) = &self.state else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(Read::Index(index))) => {
                self.project = Some(index);
                self.poll();
            }
            Ok(Ok(Read::Solid(solid))) => {
                let (about, surface) = *solid;
                self.state = State::Ready(Box::new(Loaded {
                    about,
                    viewer: Viewer::preview(surface),
                }));
            }
            Ok(Ok(Read::Flat(flat))) => self.state = State::Drawing(flat),
            Ok(Err(message)) => self.state = State::Failed(message),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.state = State::Failed(tr("The file could not be read.").to_owned());
            }
        }
    }

    pub fn reading(&self) -> bool {
        matches!(self.state, State::Reading(_))
    }

    pub fn failure(&self) -> Option<&str> {
        match &self.state {
            State::Failed(message) => Some(message),
            _ => None,
        }
    }

    pub fn loaded(&mut self) -> Option<(&About, &mut Viewer, &Source)> {
        match &mut self.state {
            State::Ready(loaded) => Some((&loaded.about, &mut loaded.viewer, &self.source)),
            _ => None,
        }
    }

    /// The drawing, when the file was a DXF.
    pub fn flat(&self) -> Option<&Flat> {
        match &self.state {
            State::Drawing(flat) => Some(flat),
            _ => None,
        }
    }

    pub fn about(&self) -> Option<&About> {
        match &self.state {
            State::Ready(loaded) => Some(&loaded.about),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TETRA: &str = "solid t
facet normal 0 0 0
outer loop
vertex 0 0 0
vertex 0 1 0
vertex 1 0 0
endloop
endfacet
facet normal 0 0 0
outer loop
vertex 0 0 0
vertex 1 0 0
vertex 0 0 1
endloop
endfacet
facet normal 0 0 0
outer loop
vertex 0 0 0
vertex 0 0 1
vertex 0 1 0
endloop
endfacet
facet normal 0 0 0
outer loop
vertex 1 0 0
vertex 0 1 0
vertex 0 0 1
endloop
endfacet
endsolid t
";

    #[test]
    fn a_file_is_read_measured_and_turned_into_a_surface() {
        let dir = std::env::temp_dir().join(format!("vortia-stlview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tetra.stl");
        std::fs::write(&file, TETRA).unwrap();
        let (about, surface) = load(&file).unwrap();
        let About::Stl(summary) = about else {
            panic!("an STL is described as an STL");
        };
        assert!(summary.closed());
        assert!((summary.volume.unwrap() - 1.0 / 6.0).abs() < 1e-12);
        assert_eq!(surface.triangle_count(), 4);
        assert_eq!(surface.patches.len(), 1);
        assert_eq!(surface.patches[0].name, "tetra");
        assert_eq!(surface.extent, [1.0; 3]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_view_reads_on_a_thread_and_reports_a_bad_file() {
        let dir = std::env::temp_dir().join(format!("vortia-stlview-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("nope.stl");
        std::fs::write(&file, b"not an stl").unwrap();
        let mut view = StlView::open(file, || {});
        for _ in 0..200 {
            view.poll();
            if !view.reading() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(view.failure().is_some());
        assert!(view.loaded().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_fluent_case_is_read_as_a_mesh_with_its_boundaries() {
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests/cff/hex.cas.h5");
        let (about, surface) = load(&file).unwrap();
        let About::Case(lines) = about else {
            panic!("a case is described as a case");
        };
        assert_eq!(surface.cells, 1);
        assert_eq!(surface.patches.len(), 3);
        assert!(lines[0].contains('1') && lines[0].contains('6') && lines[0].contains('8'));
        assert!(
            lines[1].contains("inlet (1)") && lines[1].contains("wall (4)"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_broken_case_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("vortia-case-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bad.cas.h5");
        std::fs::write(&file, b"not hdf5 at all").unwrap();
        assert!(load(&file).is_err());
        assert!(load(Path::new("/no/such/file.cas.h5")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A DXF in millimetres: a 20 mm square and a circle of radius 5 mm on another layer.
    const DRAWING: &str = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n8\nholes\n10\n30\n20\n10\n40\n5\n0\nLWPOLYLINE\n8\nouter\n90\n4\n70\n1\n10\n0\n20\n0\n10\n20\n20\n0\n10\n20\n20\n20\n10\n0\n20\n20\n0\nENDSEC\n0\nEOF\n";

    #[test]
    fn a_dxf_is_shown_as_a_drawing_with_what_it_holds() {
        let dir = std::env::temp_dir().join(format!("vortia-stlview-dxf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plate.dxf");
        std::fs::write(&file, DRAWING).unwrap();
        let mut view = StlView::open(file, || {});
        for _ in 0..500 {
            view.poll();
            if !view.reading() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(view.failure().is_none(), "{:?}", view.failure());
        assert!(view.loaded().is_none(), "a drawing has no surface to turn");
        let flat = view.flat().expect("a DXF is a drawing");
        assert_eq!(flat.drawing.outlines.len(), 2);
        assert!(flat.lines[0].contains('2'), "{:?}", flat.lines);
        assert!(
            flat.lines[1].contains("35.00") && flat.lines[1].contains("20.00"),
            "{:?}",
            flat.lines
        );
        assert!(
            flat.lines[2].contains("holes") && flat.lines[2].contains("outer"),
            "{:?}",
            flat.lines
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_dxf_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("vortia-dxf-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bad.dxf");
        std::fs::write(&file, b"0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n40\nabc").unwrap();
        assert!(drawing(&file).is_err());
        assert!(drawing(Path::new("/no/such/file.dxf")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A unit tetrahedron as the four positions and the twelve indices of its faces.
    fn tetra_buffer() -> Vec<u8> {
        let mut bytes = Vec::new();
        for v in [
            [0.0f32, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ] {
            for c in v {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        for i in [0u16, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3] {
            bytes.extend_from_slice(&i.to_le_bytes());
        }
        bytes
    }

    fn base64(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
            for k in 0..4 {
                if k <= chunk.len() {
                    out.push(A[((n >> (18 - 6 * k)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    fn gltf_json(uri: Option<&str>, length: usize) -> String {
        let uri = uri.map_or(String::new(), |u| format!(r#","uri":"{u}""#));
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
"buffers":[{{"byteLength":{length}{uri}}}],
"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":48}},{{"buffer":0,"byteOffset":48,"byteLength":24}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,1]}},
{{"bufferView":1,"componentType":5123,"count":12,"type":"SCALAR"}}]}}"#
        )
    }

    fn glb() -> Vec<u8> {
        let mut json = gltf_json(None, 72).into_bytes();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let bin = tetra_buffer();
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut out = b"glTF".to_vec();
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&u32::try_from(total).unwrap().to_le_bytes());
        out.extend_from_slice(&u32::try_from(json.len()).unwrap().to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&json);
        out.extend_from_slice(&u32::try_from(bin.len()).unwrap().to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
        out
    }

    /// Every extension Home claims to open reads for real: a real file of that kind goes
    /// through the same `load` the window's drop target and the Show button use.
    #[test]
    fn every_claimed_geometry_extension_opens_a_real_file() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let dir = tempfile::tempdir().unwrap();
        let mut opened = Vec::new();
        for &ext in crate::openfile::GEOMETRY {
            let file = dir.path().join(format!("part.{ext}"));
            match ext {
                "stl" => std::fs::write(&file, TETRA).unwrap(),
                "obj" => std::fs::write(&file, "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n").unwrap(),
                "ply" => std::fs::write(
                    &file,
                    "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nelement face 4\nproperty list uchar int vertex_indices\nend_header\n0 0 0\n1 0 0\n0 1 0\n0 0 1\n3 0 2 1\n3 0 1 3\n3 0 3 2\n3 1 2 3\n",
                )
                .unwrap(),
                "gltf" => {
                    let uri = format!("data:application/octet-stream;base64,{}", base64(&tetra_buffer()));
                    std::fs::write(&file, gltf_json(Some(&uri), 72)).unwrap();
                }
                "glb" => std::fs::write(&file, glb()).unwrap(),
                "step" | "stp" => {
                    std::fs::copy(data.join("vortia-cad/tests/data/cylinder-mm.step"), &file).unwrap();
                }
                "dxf" => std::fs::write(&file, DRAWING).unwrap(),
                "h5" => {
                    std::fs::copy(data.join("vortia-mesh/tests/cff/hex.cas.h5"), &file).unwrap();
                }
                "msh" => {
                    std::fs::copy(data.join("vortia-mesh/tests/fluent/box.msh"), &file).unwrap();
                }
                "wbpj" => {
                    std::fs::write(&file, wbpj()).unwrap();
                    let fluent = dir.path().join("part_files/dp0/FFF/Fluent");
                    std::fs::create_dir_all(&fluent).unwrap();
                    std::fs::copy(data.join("vortia-mesh/tests/cff/hex.cas.h5"), fluent.join("FFF-1.cas.h5")).unwrap();
                    std::fs::write(fluent.join("FFF-1-08120.dat.h5"), b"results").unwrap();
                }
                other => panic!("the claimed extension .{other} has no fixture here: add one"),
            }
            assert_eq!(
                crate::openfile::classify(&file),
                crate::openfile::Kind::Geometry,
                ".{ext}"
            );
            // A drawing is shown flat, not as a surface: it has its own reader.
            let read = if ext == "dxf" {
                drawing(&file).map(|_| ())
            } else {
                load(&file).map(|_| ())
            };
            assert!(read.is_ok(), ".{ext} did not open: {read:?}");
            opened.push(ext);
        }
        assert_eq!(opened.len(), crate::openfile::GEOMETRY.len());
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_panic() {
        assert!(load(Path::new("/no/such/file.stl")).is_err());
    }

    /// A Workbench project as it lists its files: the set-up case, the solved one and its
    /// results, in the `<name>_files` folder.
    fn wbpj() -> String {
        let reference = |n: u32, shown: &str, cell: &str| {
            format!(
                "<Object Name=\"/FileContainer/FileReference:F{n}\" Version=\"1.0\">\
                 <member-data valType=\"String\">{{\"DisplayText\": \"{shown}\", \
                 \"ContainerAssociations\": [\"{cell}\"], \
                 \"Location\": r\"$(ProjectName)_files\\dp0\\FFF\\Fluent\\{shown}\"}}</member-data></Object>"
            )
        };
        format!(
            "<?xml version=\"1.0\"?><Storage>{}{}{}</Storage>",
            reference(7, "FFF-Setup-Output.cas.h5", "Setup"),
            reference(10, "FFF-1.cas.h5", "Solution"),
            reference(11, "FFF-1-08120.dat.h5", "Solution"),
        )
    }

    #[test]
    fn a_workbench_project_opens_its_solved_case() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Practice.wbpj");
        std::fs::write(&project, wbpj()).unwrap();
        let fluent = dir.path().join("Practice_files/dp0/FFF/Fluent");
        std::fs::create_dir_all(&fluent).unwrap();
        let hex = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests/cff/hex.cas.h5");
        std::fs::copy(&hex, fluent.join("FFF-1.cas.h5")).unwrap();
        std::fs::write(fluent.join("FFF-1-08120.dat.h5"), b"results").unwrap();

        let (about, surface) = load(&project).unwrap();
        let About::Case(lines) = about else {
            panic!("a project is described as a case");
        };
        assert_eq!(surface.cells, 1);
        assert!(
            lines[0].contains("Practice") && lines[0].contains("FFF-1.cas.h5"),
            "{lines:?}"
        );
        assert!(lines[1].contains("FFF-1-08120.dat.h5"), "{lines:?}");
    }

    #[test]
    fn open_data_with_its_sibling_case_only() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("step.DAT.H5");
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::copy(root.join("../vortia-cli/tests/step.dat.h5"), &data).unwrap();
        assert!(is_data(&data));
        assert!(!is_data(Path::new("other.cas.h5")));
        assert!(ProjectIndex::from_data(&data).is_err());
        let case = dir.path().join("HEX.cas.h5");
        std::fs::copy(root.join("../vortia-mesh/tests/cff/hex.cas.h5"), &case).unwrap();
        let mut view = StlView::open(data.clone(), || {});
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while view.reading() {
            assert!(std::time::Instant::now() < deadline);
            view.poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(view.loaded().is_some(), "{:?}", view.failure());
        let index = view.project.unwrap();
        assert_eq!(index.entries[0].0, case);
        assert_eq!(index.saved, Some((0, "SV_P".into())));
        let alias = dir.path().join("hex.cas.h5");
        if !alias.exists() {
            std::fs::copy(case, alias).unwrap();
            assert!(ProjectIndex::from_data(&data).is_err());
        }
    }

    #[test]
    fn switch_project_mesh_after_a_failed_preview() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("P.wbpj");
        std::fs::write(&project, wbpj()).unwrap();
        let folder = dir.path().join("P_files/dp0/FFF/Fluent");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("FFF-1.cas.h5"), "bad").unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests/cff/hex.cas.h5"),
            folder.join("FFF-Setup-Output.cas.h5"),
        )
        .unwrap();
        let mut view = StlView::open(project.clone(), || {});
        let wait = |v: &mut StlView| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while v.reading() {
                assert!(std::time::Instant::now() < deadline);
                v.poll();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        wait(&mut view);
        assert!(view.failure().is_some());
        let index = view.project.as_ref().unwrap();
        assert_eq!(
            (index.selected, index.entries.len(), index.missing),
            (Some(1), 2, 1)
        );
        view.select(99, || {});
        assert!(view.failure().is_some());
        view.select(0, || {});
        wait(&mut view);
        assert!(view.loaded().is_some());
        assert_eq!(view.path, project);
        assert_eq!(view.project.unwrap().selected, Some(0));
    }

    #[test]
    fn a_workbench_project_without_its_folder_says_which_folder() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("Practice.wbpj");
        std::fs::write(&project, wbpj()).unwrap();
        let Err(why) = load(&project) else {
            panic!("there is nothing to open");
        };
        assert!(
            why.contains("Practice_files") && why.contains("FFF-1.cas.h5"),
            "{why}"
        );
    }

    #[test]
    fn a_traditional_fluent_mesh_is_read() {
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests/fluent/hex.msh");
        let (about, surface) = load(&file).unwrap();
        assert!(matches!(about, About::Case(_)));
        assert!(surface.cells > 0);
    }
}
