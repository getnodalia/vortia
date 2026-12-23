// SPDX-License-Identifier: GPL-3.0-or-later
//! The pictures of the recent cases and studies: the last result of a case
//! or its mesh, the plate or the piece of a
//! study. They are drawn on the background thread of `nodalia_theme::thumbs`, which keeps them on
//! disk. Nothing is solved to draw them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, TextureId, pos2};
use nodalia_theme::for_egui::color;
use nodalia_theme::thumbs::{self, Thumbnail, Thumbs};
use nodalia_theme::{Accent, Mode, engineering as eng};

use crate::heat::Hole;
use crate::project::Study;
use crate::surface::Surface;
use crate::{drawn_plate, fieldview, viewer};

/// The canvas a picture is drawn on, in points: the shape of Home's frame at twice its size.
const CANVAS: (u32, u32) = (124, 80);
const MARGIN: f32 = 8.0;
/// The most the mesh and the field may weigh on disk for a case to have a picture: they are read
/// whole to draw it.
const MAX_CASE_BYTES: u64 = 48 << 20;
/// The mesh of a case, inside its folder.
const MESH: &str = "constant/polyMesh";

/// The fields that tell a case apart, the best first.
const FIELDS: [&str; 3] = ["U", "T", "p"];

/// A recent case or study, and its picture once it is drawn.
pub(super) struct Recent {
    pub path: PathBuf,
    pub picture: Option<TextureId>,
}

/// The pictures of the recent cases and studies.
pub(super) struct Pictures {
    pub thumbs: Thumbs,
    /// For each case, when its folder last changed and the file its picture is drawn from.
    sources: HashMap<PathBuf, (SystemTime, PathBuf)>,
}

impl Pictures {
    pub fn new() -> Self {
        Self::with(Thumbs::new("vortia", Arc::new(render)))
    }

    /// Without a copy on disk.
    pub fn in_memory() -> Self {
        Self::with(Thumbs::in_dir(None, Arc::new(render)))
    }

    fn with(thumbs: Thumbs) -> Self {
        Self {
            thumbs,
            sources: HashMap::new(),
        }
    }

    /// The recent files with the pictures that are ready; the others start being drawn.
    pub fn list(&mut self, ctx: &egui::Context, recent: &[PathBuf]) -> Vec<Recent> {
        recent
            .iter()
            .map(|path| Recent {
                path: path.clone(),
                picture: self
                    .thumbs
                    .enabled()
                    .then(|| self.source(path))
                    .flatten()
                    .and_then(|source| self.thumbs.get(ctx, source.to_str()?))
                    .map(|(texture, _)| texture),
            })
            .collect()
    }

    /// The file a picture is drawn from: the study itself, or [`source_of_case`], looked for again
    /// only when something was added to the folder of the case.
    fn source(&mut self, path: &Path) -> Option<PathBuf> {
        if crate::project::is_study(path) {
            return Some(path.to_path_buf());
        }
        let changed = std::fs::metadata(path).ok()?.modified().ok()?;
        if let Some((when, source)) = self.sources.get(path)
            && *when == changed
        {
            return Some(source.clone());
        }
        let (source, settled) = source_of_case(path);
        if settled {
            self.sources
                .insert(path.to_path_buf(), (changed, source.clone()));
        }
        Some(source)
    }
}

/// The file the picture of a case is drawn from: a field of the last time written, or the list of
/// patches of its mesh when nothing has run. And whether that is the last word: a run makes the
/// folder of a time before it writes the fields in it.
fn source_of_case(case: &Path) -> (PathBuf, bool) {
    let mesh = case.join(MESH).join("boundary");
    let last = vortia_fields::times(case)
        .unwrap_or_default()
        .into_iter()
        .rfind(|t| t.value > 0.0);
    let Some(last) = last else {
        return (mesh, true);
    };
    let field = FIELDS
        .iter()
        .map(|name| case.join(&last.name).join(name))
        .find(|file| file.is_file());
    match field {
        Some(file) => (file, true),
        None => (mesh, false),
    }
}

/// The picture of the study at `path`, or of the case it is a file of (see [`source_of_case`]).
fn render(path: &Path) -> Option<Thumbnail> {
    if crate::project::is_study(path) {
        return study(&Study::load(path).ok()?);
    }
    let folder = path.parent()?;
    let (case, field) = if folder.ends_with(MESH) {
        (folder.parent()?.parent()?, None)
    } else {
        let time = folder.file_name()?.to_str()?;
        (folder.parent()?, Some((time, path.file_name()?.to_str()?)))
    };
    let weight: u64 = std::fs::read_dir(case.join(MESH))
        .ok()?
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .chain(field.and_then(|_| std::fs::metadata(path).ok()))
        .map(|m| m.len())
        .sum();
    if weight > MAX_CASE_BYTES {
        return None;
    }
    let surface = Surface::read(case).ok()?;
    let values =
        field.and_then(|(time, name)| fieldview::read(case, time, name, surface.cells).ok());
    paint(|painter, rect| viewer::picture(painter, rect, &surface, values.as_ref()))
}

/// On paper whatever the theme, because the picture is kept on disk.
fn paint(draw: impl FnMut(&egui::Painter, Rect)) -> Option<Thumbnail> {
    let paper = color(eng::palette(Mode::Light, Accent::Vortia).surface_raised);
    thumbs::paint(CANVAS.0, CANVAS.1, None, paper, draw)
}

fn study(study: &Study) -> Option<Thumbnail> {
    let p = eng::palette(Mode::Light, Accent::Vortia);
    let (fill, line) = (color(p.accent_subtle), color(p.accent_default));
    let loops = match study {
        Study::Heat(s) => match &s.drawn {
            Some(sketch) => outline(sketch)?,
            None => plate(s.width, s.height, s.hole, s.hole_at, s.hole_size),
        },
        Study::Stress(s) => match &s.drawn {
            Some(sketch) => outline(sketch)?,
            None => plate(s.width, s.height, s.hole, s.hole_at, s.hole_size),
        },
        Study::Solids(s) => match (&s.piece, &s.imported) {
            (Some(piece), _) => outline(&piece.sketch)?,
            // Its mesh is in the deck it came from.
            (None, Some(_)) => return None,
            (None, None) => return block(s.size, line),
        },
    };
    paint(|painter, rect| {
        let loops = fit(&loops, rect);
        fill_loops(painter, rect, &loops, fill);
        for l in &loops {
            painter.add(Shape::closed_line(l.clone(), Stroke::new(2.0, line)));
        }
    })
}

/// The loops of a drawing, the holes after the outside.
fn outline(sketch: &vortia_sketch::Sketch) -> Option<Vec<Vec<[f64; 2]>>> {
    let loops = drawn_plate::loops(sketch).ok()?;
    Some(
        loops
            .iter()
            .map(|l| {
                l.iter()
                    .flat_map(|e| e.points.iter().map(|p| [p.0, p.1]))
                    .collect()
            })
            .collect(),
    )
}

fn plate(width: f64, height: f64, hole: Hole, at: [f64; 2], size: f64) -> Vec<Vec<[f64; 2]>> {
    let corners = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let [x, y] = at;
    let mut loops = vec![corners(0.0, 0.0, width, height)];
    match hole {
        Hole::None => {}
        Hole::Square => loops.push(corners(x - size, y - size, x + size, y + size)),
        Hole::Round => loops.push(
            (0..32)
                .map(|i| {
                    let (s, c) = (f64::from(i) * std::f64::consts::TAU / 32.0).sin_cos();
                    [x + size * c, y + size * s]
                })
                .collect(),
        ),
    }
    loops
}

/// A block seen from a corner, its three faces in three shades of `line`.
fn block(size: [f64; 3], line: Color32) -> Option<Thumbnail> {
    let [a, b, c] = size;
    let (cos, sin) = (30f64.to_radians().cos(), 0.5);
    let at = |x: f64, y: f64, z: f64| [(x - z) * cos, y - (x + z) * sin];
    // The three faces that meet at the corner nearest to the viewer.
    let faces = [
        (
            [at(a, 0., 0.), at(a, 0., c), at(a, b, c), at(a, b, 0.)],
            0.45,
        ),
        (
            [at(0., 0., c), at(a, 0., c), at(a, b, c), at(0., b, c)],
            0.6,
        ),
        (
            [at(0., b, 0.), at(a, b, 0.), at(a, b, c), at(0., b, c)],
            0.8,
        ),
    ];
    let loops: Vec<Vec<[f64; 2]>> = faces.iter().map(|(f, _)| f.to_vec()).collect();
    paint(|painter, rect| {
        for (points, (_, light)) in fit(&loops, rect).into_iter().zip(faces) {
            painter.add(Shape::convex_polygon(
                points,
                line.lerp_to_gamma(Color32::WHITE, light),
                Stroke::new(1.5, line),
            ));
        }
    })
}

/// The loops on the canvas, all at one scale. Empty when there is nothing that can be drawn.
fn fit(loops: &[Vec<[f64; 2]>], rect: Rect) -> Vec<Vec<Pos2>> {
    let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for [x, y] in loops.iter().flatten() {
        low = [low[0].min(*x), low[1].min(*y)];
        high = [high[0].max(*x), high[1].max(*y)];
    }
    let size = [high[0] - low[0], high[1] - low[1]];
    let inner = rect.shrink(MARGIN);
    let scale = (f64::from(inner.width()) / size[0]).min(f64::from(inner.height()) / size[1]);
    if !scale.is_finite() || scale <= 0.0 {
        return Vec::new();
    }
    let middle = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
    loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|[x, y]| {
                    pos2(
                        inner.center().x + ((x - middle[0]) * scale) as f32,
                        inner.center().y - ((y - middle[1]) * scale) as f32,
                    )
                })
                .collect()
        })
        .collect()
}

/// Fills what is inside an odd number of loops, a row at a time: the outline may be of any shape
/// and have holes.
fn fill_loops(painter: &egui::Painter, rect: Rect, loops: &[Vec<Pos2>], fill: Color32) {
    const ROW: f32 = 0.5;
    let rows = (rect.height() / ROW) as usize;
    for row in 0..rows {
        let top = rect.top() + row as f32 * ROW;
        let y = top + ROW / 2.0;
        let mut cuts: Vec<f32> = Vec::new();
        for l in loops {
            for (i, a) in l.iter().enumerate() {
                let Some(b) = l.get((i + 1) % l.len()) else {
                    continue;
                };
                if (a.y > y) != (b.y > y) {
                    cuts.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
        }
        cuts.sort_by(f32::total_cmp);
        for pair in cuts.chunks(2) {
            if let [from, to] = pair {
                let span = Rect::from_min_max(pos2(*from, top), pos2(*to, top + ROW));
                painter.rect_filled(span, 0.0, fill);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many colours a picture has: a blank one has a single one.
    fn colours(t: &Thumbnail) -> usize {
        t.rgba
            .chunks(4)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }

    fn pixel(t: &Thumbnail, x: u32, y: u32) -> &[u8] {
        let i = ((y * t.width + x) * 4) as usize;
        &t.rgba[i..i + 4]
    }

    #[test]
    fn a_case_shows_its_mesh_and_one_without_a_mesh_keeps_the_icon() {
        let case = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../vortia-foamfile/tests/data/cavity-ascii");
        let mesh = case.join(MESH).join("boundary");
        let picture = render(&mesh).unwrap();
        assert_eq!((picture.width, picture.height), CANVAS);
        assert!(colours(&picture) > 8, "{}", colours(&picture));
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("system")).unwrap();
        std::fs::write(dir.path().join("system/controlDict"), "").unwrap();
        assert_eq!(render(&source_of_case(dir.path()).0), None);
    }

    #[test]
    fn a_case_that_ran_shows_its_last_result() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../vortia-foamfile/tests/data/cavity-ascii");
        let (source, settled) = source_of_case(&example);
        assert!(
            settled && source.ends_with("0.01/U"),
            "{}",
            source.display()
        );
        let result = render(&source).unwrap();
        assert_ne!(
            result,
            render(&example.join(MESH).join("boundary")).unwrap()
        );

        // A time whose fields are still being written is looked at again on the next frame.
        let dir = tempfile::tempdir().unwrap();
        let mut pictures = Pictures::in_memory();
        std::fs::create_dir(dir.path().join("1")).unwrap();
        let source = pictures.source(dir.path()).unwrap();
        assert!(source.ends_with("constant/polyMesh/boundary"));
        std::fs::write(dir.path().join("1/U"), "").unwrap();
        assert!(pictures.source(dir.path()).unwrap().ends_with("1/U"));
    }

    #[test]
    fn a_plate_shows_its_hole_and_a_block_its_faces() {
        let dir = tempfile::tempdir().unwrap();
        let mut setup = crate::stress::Stress::new("").setup;
        (setup.width, setup.height) = (1.0, 0.6);
        (setup.hole, setup.hole_at, setup.hole_size) = (Hole::Round, [0.5, 0.3], 0.1);
        setup.drawn = None;
        let file = dir.path().join("plate.vstress");
        Study::Stress(setup).save(&file).unwrap();
        let picture = render(&file).unwrap();
        let (hole, body) = (pixel(&picture, 62, 40), pixel(&picture, 30, 40));
        assert_eq!(hole, pixel(&picture, 1, 1), "the hole shows the paper");
        assert_ne!(body, hole);

        let setup = crate::solids::Setup {
            piece: None,
            ..Default::default()
        };
        let file = dir.path().join("block.vsolid");
        Study::Solids(setup).save(&file).unwrap();
        assert!(colours(&render(&file).unwrap()) > 4);
    }

    #[test]
    fn a_drawn_plate_shows_its_outline() {
        let mut setup = crate::heat::Heat::new("").setup;
        setup.drawn = Some(drawn_plate::Start::ALL[2].sketch());
        let picture = study(&Study::Heat(setup)).unwrap();
        // An L has its body at the bottom left and paper at the top right of its box.
        assert_ne!(pixel(&picture, 40, 65), pixel(&picture, 80, 15));
        assert_eq!(pixel(&picture, 80, 15), pixel(&picture, 1, 1));
    }

    #[test]
    fn a_damaged_or_flat_study_has_no_picture_to_crash_on() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("broken.vheat");
        std::fs::write(&file, "{\"format\":").unwrap();
        assert_eq!(render(&file), None);
        assert_eq!(render(&dir.path().join("gone.vheat")), None);
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(124.0, 80.0));
        assert!(fit(&[], canvas).is_empty());
        assert!(fit(&[vec![[f64::NAN, 0.0]]], canvas).is_empty());
        assert!(fit(&[vec![[1.0, 1.0], [1.0, 1.0]]], canvas).is_empty());
    }
}
