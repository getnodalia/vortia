//! The outside of a mesh, for the viewer: the boundary faces of a case as triangles, grouped by
//! patch, and the camera that looks at them. Nothing here draws; [`Camera::project`] turns the
//! triangles into screen triangles, back to front, and the viewer paints those.

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use vortia_foamfile::dict::{Dictionary, Entry};
use vortia_foamfile::{FoamFile, RawPolyMesh};

/// The most triangles a surface keeps; a mesh beyond it is cut off, and says so.
pub const MAX_TRIANGLES: usize = 2_000_000;

/// One patch of the mesh, as a run of triangles and of faces of the surface.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchSurface {
    pub name: String,
    /// `patch`, `wall`, `empty`, `wedge`, …
    pub kind: String,
    /// The faces of the patch that made it into the surface.
    pub faces: usize,
    /// The mesh's number of the patch's first face.
    start_face: usize,
    triangles: std::ops::Range<usize>,
    face_range: std::ops::Range<usize>,
    /// The edges that only one face of the patch has: its border.
    border: std::ops::Range<usize>,
}

/// The boundary of a mesh.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Surface {
    positions: Vec<[f32; 3]>,
    /// The point of the mesh each of those is.
    position_source: Vec<u32>,
    triangles: Vec<[u32; 3]>,
    /// The cell each triangle's face belongs to.
    triangle_cells: Vec<u32>,
    /// The face of the surface each triangle is a part of, and the face of the mesh each of
    /// those is.
    triangle_faces: Vec<u32>,
    face_source: Vec<u32>,
    /// The first point of each face in `loops`, and one more at the end.
    face_starts: Vec<u32>,
    loops: Vec<u32>,
    /// The borders of the patches, one run per patch.
    borders: Vec<[u32; 2]>,
    pub patches: Vec<PatchSurface>,
    pub centre: [f32; 3],
    /// Half the longest side of the box around the surface.
    pub radius: f32,
    /// The box's extent along x, y and z.
    pub extent: [f32; 3],
    /// How many cells the mesh has.
    pub cells: usize,
    /// Set when the surface stopped at [`MAX_TRIANGLES`].
    pub truncated: bool,
    /// Whether the case stands along z: its weight points down it, or what turns does so about it.
    pub upright: bool,
}

/// Whether the case is one to look at with z up, from the files that say what is down or what
/// turns. A file that cannot be read says nothing.
fn stands_along_z(case: &Path) -> bool {
    let read = |name: &str| {
        let file = FoamFile::open(case.join("constant").join(name)).ok()?;
        file.dictionary().ok().map(|(_, d)| d)
    };
    if let Some(weight) = read("g").and_then(|d| along(&d, "value")) {
        return weight[2] < 0.0 && weight[2].abs() > weight[0].hypot(weight[1]);
    }
    let turns = |d: &Dictionary| {
        let axis = find_axis(d);
        axis.is_some_and(|[x, y, z]| z.abs() > x.hypot(y))
    };
    ["MRFProperties", "dynamicMeshDict"]
        .iter()
        .any(|name| read(name).is_some_and(|d| turns(&d)))
}

/// The vector `key` of a dictionary.
fn along(d: &Dictionary, key: &str) -> Option<[f64; 3]> {
    match d.value(key)?.as_list()? {
        [x, y, z] => Some([x.as_scalar()?, y.as_scalar()?, z.as_scalar()?]),
        _ => None,
    }
}

/// The first `axis` of a dictionary or of those inside it.
fn find_axis(d: &Dictionary) -> Option<[f64; 3]> {
    along(d, "axis").or_else(|| {
        d.entries().find_map(|(_, entry)| match entry {
            Entry::Dict(inner) => find_axis(inner),
            _ => None,
        })
    })
}

impl Surface {
    /// The boundary faces of the mesh; faces that point outside the point list are left out.
    pub fn from_mesh(mesh: &RawPolyMesh) -> Self {
        let mut surface = Surface::default();
        let points: Vec<[f32; 3]> = mesh
            .points
            .iter()
            .map(|p| [p.x as f32, p.y as f32, p.z as f32])
            .collect();
        surface.face_starts.push(0);
        surface.cells = mesh
            .owner
            .iter()
            .chain(&mesh.neighbour)
            .max()
            .map_or(0, |&highest| highest.saturating_add(1));
        'patches: for patch in &mesh.patches {
            let first_triangle = surface.triangles.len();
            let first_face = surface.face_starts.len().saturating_sub(1);
            let end = patch.start_face.saturating_add(patch.n_faces);
            for face_index in patch.start_face..end.min(mesh.faces.len()) {
                let face = mesh.faces.face(face_index);
                if face.len() < 3 || face.iter().any(|&i| i >= points.len()) {
                    continue;
                }
                let triangles = face.len() - 2;
                if surface.triangles.len() + triangles > MAX_TRIANGLES {
                    surface.truncated = true;
                    surface.push_patch(patch, first_triangle, first_face);
                    break 'patches;
                }
                // A fan from the first point: boundary faces are convex in a mesh worth running.
                let Some(&a) = face.first() else { continue };
                for pair in face.windows(2).skip(1) {
                    if let [b, c] = pair {
                        surface.triangles.push([a as u32, *b as u32, *c as u32]);
                    }
                }
                let cell = mesh
                    .owner
                    .get(face_index)
                    .map_or(0, |&c| u32::try_from(c).unwrap_or(u32::MAX));
                surface.triangle_faces.extend(std::iter::repeat_n(
                    u32::try_from(surface.face_source.len()).unwrap_or(u32::MAX),
                    triangles,
                ));
                surface
                    .face_source
                    .push(u32::try_from(face_index).unwrap_or(u32::MAX));
                surface
                    .triangle_cells
                    .extend(std::iter::repeat_n(cell, triangles));
                surface.loops.extend(face.iter().map(|&i| i as u32));
                surface.face_starts.push(surface.loops.len() as u32);
            }
            surface.push_patch(patch, first_triangle, first_face);
        }
        surface.fit(points);
        surface
    }

    /// An STL surface as one patch: each triangle is a face, so a border is an open edge (a hole
    /// in the surface), and a closed solid has none.
    pub fn from_stl(name: &str, stl: &vortia_mesh::stl::Stl) -> Self {
        Self::of_triangles(stl, [(name, 0..stl.triangles.len())])
    }

    /// An STL surface with a patch for each of its parts.
    pub fn from_parts(stl: &vortia_mesh::stl::Stl) -> Self {
        let parts = stl.parts.iter().map(|p| (p.name.as_str(), p.start..p.end));
        Self::of_triangles(stl, parts)
    }

    /// The runs of triangles of an STL surface, a patch each.
    fn of_triangles<'a>(
        stl: &vortia_mesh::stl::Stl,
        patches: impl IntoIterator<Item = (&'a str, std::ops::Range<usize>)>,
    ) -> Self {
        let mut surface = Surface::default();
        let points: Vec<[f32; 3]> = stl
            .vertices
            .iter()
            .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
            .collect();
        surface.face_starts.push(0);
        let kept = stl.triangles.len().min(MAX_TRIANGLES);
        surface.truncated = kept < stl.triangles.len();
        for (name, run) in patches {
            let first = surface.triangles.len();
            let run = run.start.min(kept)..run.end.min(kept);
            for (n, triangle) in run
                .clone()
                .zip(stl.triangles.get(run.clone()).unwrap_or(&[]))
            {
                if triangle.iter().any(|&i| i as usize >= points.len()) {
                    continue;
                }
                let n = u32::try_from(n).unwrap_or(u32::MAX);
                surface.triangles.push(*triangle);
                surface.triangle_cells.push(n);
                surface
                    .triangle_faces
                    .push(u32::try_from(surface.face_source.len()).unwrap_or(u32::MAX));
                surface.face_source.push(n);
                surface.loops.extend(triangle);
                surface.face_starts.push(surface.loops.len() as u32);
            }
            // Each triangle is a face.
            let all = first..surface.triangles.len();
            surface.patches.push(PatchSurface {
                name: name.to_owned(),
                kind: "wall".to_owned(),
                faces: all.len(),
                start_face: run.start,
                triangles: all.clone(),
                face_range: all,
                border: 0..0,
            });
        }
        surface.cells = surface.triangles.len();
        surface.fit(points);
        surface
    }

    fn push_patch(
        &mut self,
        patch: &vortia_foamfile::RawPatch,
        first_triangle: usize,
        first_face: usize,
    ) {
        let last_face = self.face_starts.len().saturating_sub(1);
        self.patches.push(PatchSurface {
            name: patch.name.clone(),
            kind: patch.kind.clone(),
            faces: last_face.saturating_sub(first_face),
            start_face: patch.start_face,
            triangles: first_triangle..self.triangles.len(),
            face_range: first_face..last_face,
            border: 0..0,
        });
    }

    /// Keeps the points the faces use, renumbered, and measures the box around them.
    fn fit(&mut self, points: Vec<[f32; 3]>) {
        let mut renumber = vec![u32::MAX; points.len()];
        let mut kept = Vec::new();
        let mut source = Vec::new();
        let mut take = |i: u32| -> u32 {
            let slot = renumber.get_mut(i as usize);
            match slot {
                Some(slot) if *slot != u32::MAX => *slot,
                Some(slot) => {
                    let new = kept.len() as u32;
                    *slot = new;
                    source.push(i);
                    kept.push(points.get(i as usize).copied().unwrap_or_default());
                    new
                }
                None => 0,
            }
        };
        for triangle in &mut self.triangles {
            for i in triangle.iter_mut() {
                *i = take(*i);
            }
        }
        for i in &mut self.loops {
            *i = take(*i);
        }
        self.positions = kept;
        self.position_source = source;
        self.find_borders();

        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for axis in 0..3 {
                if let (Some(v), Some(lo), Some(hi)) =
                    (p.get(axis), low.get_mut(axis), high.get_mut(axis))
                {
                    *lo = lo.min(*v);
                    *hi = hi.max(*v);
                }
            }
        }
        if self.positions.is_empty() || low.iter().chain(&high).any(|v| !v.is_finite()) {
            self.centre = [0.0; 3];
            self.extent = [0.0; 3];
            self.radius = 1.0;
            return;
        }
        for axis in 0..3 {
            if let (Some(lo), Some(hi), Some(c), Some(e)) = (
                low.get(axis),
                high.get(axis),
                self.centre.get_mut(axis),
                self.extent.get_mut(axis),
            ) {
                *c = (lo + hi) / 2.0;
                *e = hi - lo;
            }
        }
        let longest = self.extent.iter().copied().fold(0.0_f32, f32::max);
        self.radius = if longest > 0.0 { longest / 2.0 } else { 1.0 };
    }

    /// Puts the surface where the points of its mesh are now, when it is one that moves. What
    /// the camera fits stays as it was.
    pub fn place(&mut self, points: &[[f32; 3]]) {
        for (position, &source) in self.positions.iter_mut().zip(&self.position_source) {
            if let Some(now) = points.get(source as usize) {
                *position = *now;
            }
        }
    }

    /// The border of each patch: the edges that belong to one of its faces only.
    fn find_borders(&mut self) {
        let mut borders = Vec::new();
        for patch in &mut self.patches {
            let mut uses: std::collections::HashMap<(u32, u32), u32> =
                std::collections::HashMap::new();
            for face in patch.face_range.clone() {
                let (Some(&a), Some(&b)) =
                    (self.face_starts.get(face), self.face_starts.get(face + 1))
                else {
                    continue;
                };
                let Some(ring) = self.loops.get(a as usize..b as usize) else {
                    continue;
                };
                for (i, &from) in ring.iter().enumerate() {
                    let to = ring.get((i + 1) % ring.len()).copied().unwrap_or(from);
                    if from != to {
                        *uses.entry((from.min(to), from.max(to))).or_insert(0) += 1;
                    }
                }
            }
            let first = borders.len();
            let mut edges: Vec<[u32; 2]> = uses
                .into_iter()
                .filter(|(_, count)| *count == 1)
                .map(|((a, b), _)| [a, b])
                .collect();
            edges.sort_unstable();
            borders.extend(edges);
            patch.border = first..borders.len();
        }
        self.borders = borders;
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub fn face_count(&self) -> usize {
        self.face_starts.len().saturating_sub(1)
    }

    /// Reads `<case>/constant/polyMesh` and builds its surface.
    pub fn read(case: &Path) -> Result<Self, String> {
        let mesh = RawPolyMesh::read_case(case).map_err(|e| e.to_string())?;
        if mesh.patches.is_empty() {
            return Err(tr("The mesh has no boundary patches.").to_owned());
        }
        Ok(Self {
            upright: stands_along_z(case),
            ..Self::from_mesh(&mesh)
        })
    }
}

/// Reads the surface of a case on a thread; `wake` is called when it is ready.
pub fn spawn(case: PathBuf, wake: impl Fn() + Send + 'static) -> Receiver<Result<Surface, String>> {
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new()
        .name("vortia-surface".into())
        .spawn(move || {
            let surface = std::panic::catch_unwind(|| Surface::read(&case))
                .unwrap_or_else(|_| Err(tr("The mesh could not be read.").to_owned()));
            let _ = tx.send(surface);
            wake();
        });
    // No thread, no surface: the viewer says it could not load.
    drop(spawned);
    rx
}

/// An orthographic camera that turns around the middle of the surface, with y up, or z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Turn around the vertical axis, in radians; 0 looks along -z.
    pub yaw: f32,
    /// Height above the horizon, in radians, kept short of the poles.
    pub pitch: f32,
    /// How much of the surface fills the view: 1 fits it, 2 shows half as much.
    pub zoom: f32,
    /// The slide of the picture, in units of the surface's radius.
    pub pan: [f32; 2],
    /// A plane that cuts away what lies between it and the viewer, to see into the volume.
    pub cut: Option<Cut>,
    /// Whether z is up, instead of y.
    pub upright: bool,
}

/// A plane across one of the axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// 0, 1 or 2 for x, y or z.
    pub axis: usize,
    /// Where the plane crosses the axis.
    pub offset: f32,
}

const MAX_PITCH: f32 = 1.55;

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.4,
            zoom: 1.0,
            pan: [0.0; 2],
            cut: None,
            upright: false,
        }
    }
}

impl Camera {
    /// The first view of a surface: a flat one (a 2-D case) is seen face on, any other from
    /// a corner.
    pub fn fit(surface: &Surface) -> Self {
        let [x, y, z] = surface.extent;
        let longest = x.max(y).max(z);
        if longest > 0.0 && z < longest * 0.05 {
            Self {
                yaw: 0.0,
                pitch: 0.0,
                ..Self::default()
            }
        } else {
            Self {
                upright: surface.upright,
                ..Self::default()
            }
        }
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw - dx).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + dy).clamp(-MAX_PITCH, MAX_PITCH);
    }

    pub fn zoom_by(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.zoom = (self.zoom * factor).clamp(0.05, 500.0);
        }
    }

    /// The plane that cuts, as the direction towards the viewer and the distance along it:
    /// a point `p` is cut away when `dot(direction, p) > distance`.
    fn cutting(&self) -> Option<([f32; 3], f32)> {
        let cut = self.cut?;
        let mut direction = [0.0; 3];
        let (_, _, towards) = self.basis();
        let sign = if towards.get(cut.axis).copied().unwrap_or(0.0) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        *direction.get_mut(cut.axis)? = sign;
        Some((direction, sign * cut.offset))
    }

    /// Slides and zooms the picture so that what is around the point `at` fills it, `across`
    /// wide on the shorter side of the view. The direction it is looked from stays.
    pub fn look_near(&mut self, surface: &Surface, at: [f32; 3], across: f32) {
        let radius = surface.radius.max(f32::MIN_POSITIVE);
        if !(across.is_finite() && across > 0.0) || at.iter().any(|v| !v.is_finite()) {
            return;
        }
        let d = [
            at[0] - surface.centre[0],
            at[1] - surface.centre[1],
            at[2] - surface.centre[2],
        ];
        let (right, up, _) = self.basis();
        self.pan = [-dot(d, right) / radius, -dot(d, up) / radius];
        self.zoom = 1.0;
        self.zoom_by(2.0 * radius / across);
    }

    /// The direction from the part towards the viewer.
    pub fn towards(&self) -> [f32; 3] {
        self.basis().2
    }

    /// The directions of the screen: right, up, and towards the viewer.
    fn basis(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let towards = [cp * sy, sp, cp * cy];
        let right = [cy, 0.0, -sy];
        let up = cross(towards, right);
        if self.upright {
            // The same view with the axes moved one place on: y goes to z, z to x and x to y.
            let on = |[x, y, z]: [f32; 3]| [z, x, y];
            return (on(right), on(up), on(towards));
        }
        (right, up, towards)
    }

    /// The visible triangles, farthest first, on a screen of `size` pixels. `visible` says
    /// which patches are shown; a patch it does not list is shown.
    pub fn project(&self, surface: &Surface, size: [f32; 2], visible: &[bool]) -> Vec<Projected> {
        let (right, up, towards) = self.basis();
        let scale =
            size[0].min(size[1]) / 2.0 / surface.radius.max(f32::MIN_POSITIVE) * self.zoom * 0.9;
        let to_screen = |p: &[f32; 3]| -> [f32; 3] {
            let d = [
                p[0] - surface.centre[0],
                p[1] - surface.centre[1],
                p[2] - surface.centre[2],
            ];
            [dot(d, right), dot(d, up), dot(d, towards)]
        };
        let pixel = |c: [f32; 3]| -> [f32; 2] {
            [
                size[0] / 2.0 + (c[0] + self.pan[0] * surface.radius) * scale,
                size[1] / 2.0 - (c[1] + self.pan[1] * surface.radius) * scale,
            ]
        };
        let screen: Vec<[f32; 3]> = surface.positions.iter().map(to_screen).collect();
        let cutting = self.cutting();

        let mut out = Vec::with_capacity(surface.triangles.len());
        for (patch_index, patch) in surface.patches.iter().enumerate() {
            if !visible.get(patch_index).copied().unwrap_or(true) {
                continue;
            }
            let first = patch.triangles.start;
            for (offset, triangle) in surface
                .triangles
                .get(patch.triangles.clone())
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let [Some(a), Some(b), Some(c)] = triangle.map(|i| screen.get(i as usize).copied())
                else {
                    continue;
                };
                if let Some((direction, distance)) = cutting {
                    let [Some(p), Some(q), Some(r)] =
                        triangle.map(|i| surface.positions.get(i as usize).copied())
                    else {
                        continue;
                    };
                    let middle = [
                        (p[0] + q[0] + r[0]) / 3.0,
                        (p[1] + q[1] + r[1]) / 3.0,
                        (p[2] + q[2] + r[2]) / 3.0,
                    ];
                    if dot(direction, middle) > distance {
                        continue;
                    }
                }
                // The normal in the camera's frame: its component towards the viewer is
                // the facing, and either side of a face is lit the same.
                let (ab, ac) = (sub(b, a), sub(c, a));
                let n = cross(ab, ac);
                let length = dot(n, n).sqrt();
                if !length.is_finite() {
                    continue;
                }
                let facing = if length > 0.0 {
                    (n[2] / length).abs()
                } else {
                    0.0
                };
                out.push(Projected {
                    points: [pixel(a), pixel(b), pixel(c)],
                    depth: (a[2] + b[2] + c[2]) / 3.0,
                    light: 0.35 + 0.65 * facing,
                    patch: patch_index,
                    cell: surface
                        .triangle_cells
                        .get(first + offset)
                        .map_or(0, |&c| c as usize),
                    face: surface
                        .triangle_faces
                        .get(first + offset)
                        .and_then(|&f| surface.face_source.get(f as usize))
                        .map_or(0, |&mesh_face| {
                            (mesh_face as usize).saturating_sub(patch.start_face)
                        }),
                });
            }
        }
        out.sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
        out
    }

    /// The borders of the visible patches, with the patch each belongs to.
    pub fn borders(
        &self,
        surface: &Surface,
        size: [f32; 2],
        visible: &[bool],
    ) -> Vec<([[f32; 2]; 2], usize)> {
        let to_screen = self.pixel_projection(surface, size);
        let cutting = self.cutting();
        let mut out = Vec::new();
        for (patch_index, patch) in surface.patches.iter().enumerate() {
            if !visible.get(patch_index).copied().unwrap_or(true) {
                continue;
            }
            for edge in surface.borders.get(patch.border.clone()).unwrap_or(&[]) {
                if let (Some(p), Some(q)) = (
                    surface.positions.get(edge[0] as usize),
                    surface.positions.get(edge[1] as usize),
                ) {
                    if cut_away(cutting, p, q) {
                        continue;
                    }
                    out.push(([to_screen(p), to_screen(q)], patch_index));
                }
            }
        }
        out
    }

    /// The screen position of a point of the surface, on a screen of `size` pixels.
    pub fn pixel_projection<'a>(
        &'a self,
        surface: &'a Surface,
        size: [f32; 2],
    ) -> impl Fn(&[f32; 3]) -> [f32; 2] + 'a {
        let (right, up, _) = self.basis();
        let scale =
            size[0].min(size[1]) / 2.0 / surface.radius.max(f32::MIN_POSITIVE) * self.zoom * 0.9;
        move |p| {
            let d = [
                p[0] - surface.centre[0],
                p[1] - surface.centre[1],
                p[2] - surface.centre[2],
            ];
            [
                size[0] / 2.0 + (dot(d, right) + self.pan[0] * surface.radius) * scale,
                size[1] / 2.0 - (dot(d, up) + self.pan[1] * surface.radius) * scale,
            ]
        }
    }

    /// The outlines of the faces of the visible patches, as pairs of screen points.
    pub fn outlines(
        &self,
        surface: &Surface,
        size: [f32; 2],
        visible: &[bool],
    ) -> Vec<[[f32; 2]; 2]> {
        let to_screen = self.pixel_projection(surface, size);
        let cutting = self.cutting();
        let mut out = Vec::new();
        for (patch_index, patch) in surface.patches.iter().enumerate() {
            if !visible.get(patch_index).copied().unwrap_or(true) {
                continue;
            }
            for face in patch.face_range.clone() {
                let (Some(&a), Some(&b)) = (
                    surface.face_starts.get(face),
                    surface.face_starts.get(face + 1),
                ) else {
                    continue;
                };
                let Some(ring) = surface.loops.get(a as usize..b as usize) else {
                    continue;
                };
                for (i, &from) in ring.iter().enumerate() {
                    let to = ring.get((i + 1) % ring.len()).copied().unwrap_or(from);
                    if let (Some(p), Some(q)) = (
                        surface.positions.get(from as usize),
                        surface.positions.get(to as usize),
                    ) {
                        if cut_away(cutting, p, q) {
                            continue;
                        }
                        out.push([to_screen(p), to_screen(q)]);
                    }
                }
            }
        }
        out
    }
}

/// A triangle on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    pub points: [[f32; 2]; 3],
    /// Towards the viewer: larger is nearer.
    pub depth: f32,
    /// 0 to 1: how much light the face gets.
    pub light: f32,
    pub patch: usize,
    /// The cell the triangle's face belongs to.
    pub cell: usize,
    /// The face of the triangle, counted from the first face of its patch in the mesh.
    pub face: usize,
}

/// Whether the middle of the segment from `p` to `q` is on the side the cut takes away.
fn cut_away(cutting: Option<([f32; 3], f32)>, p: &[f32; 3], q: &[f32; 3]) -> bool {
    cutting.is_some_and(|(direction, distance)| {
        let middle = [
            (p[0] + q[0]) / 2.0,
            (p[1] + q[1]) / 2.0,
            (p[2] + q[2]) / 2.0,
        ];
        dot(direction, middle) > distance
    })
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "FoamFile { version 2.0; format ascii; class dictionary; object x; }\n";

    fn write(dir: &Path, name: &str, body: &str) {
        std::fs::create_dir_all(dir.join("constant/polyMesh")).unwrap();
        std::fs::write(
            dir.join("constant/polyMesh").join(name),
            format!("{HEADER}{body}"),
        )
        .unwrap();
    }

    /// A unit cube of one cell: two walls in one patch, the other four in another.
    fn cube(dir: &Path) {
        write(
            dir,
            "points",
            "8((0 0 0)(1 0 0)(1 1 0)(0 1 0)(0 0 1)(1 0 1)(1 1 1)(0 1 1))",
        );
        write(
            dir,
            "faces",
            "6(4(0 4 7 3)4(1 2 6 5)4(0 1 5 4)4(3 7 6 2)4(0 3 2 1)4(4 5 6 7))",
        );
        write(dir, "owner", "6(0 0 0 0 0 0)");
        write(dir, "neighbour", "0()");
        write(
            dir,
            "boundary",
            "2(sides{type wall;nFaces 2;startFace 0;}rest{type patch;nFaces 4;startFace 2;})",
        );
    }

    fn read_cube() -> Surface {
        let dir = tempfile::tempdir().unwrap();
        cube(dir.path());
        Surface::read(dir.path()).unwrap()
    }

    #[test]
    fn a_cube_is_twelve_triangles_in_two_patches() {
        let surface = read_cube();
        assert_eq!(surface.triangle_count(), 12);
        assert_eq!(surface.face_count(), 6);
        let faces: Vec<_> = surface
            .patches
            .iter()
            .map(|p| (p.name.as_str(), p.faces))
            .collect();
        assert_eq!(faces, [("sides", 2), ("rest", 4)]);
        assert_eq!(surface.centre, [0.5; 3]);
        assert_eq!(surface.extent, [1.0; 3]);
        assert_eq!(surface.radius, 0.5);
        assert!(!surface.truncated);
    }

    #[test]
    fn a_case_that_stands_along_z_is_seen_with_z_up() {
        let dir = tempfile::tempdir().unwrap();
        cube(dir.path());
        let says = |file: &str, text: &str| {
            let head = "FoamFile { version 2.0; format ascii; class dictionary; object x; }\n";
            std::fs::write(
                dir.path().join("constant").join(file),
                format!("{head}{text}"),
            )
            .unwrap();
            Camera::fit(&Surface::read(dir.path()).unwrap())
        };
        // What is up on the screen, and how the three directions of a view lie.
        let up = |c: &Camera| c.basis().1;
        let turning = "rotor { cellZone all; origin (0 0 0); axis (0 0 1); omega 1; }";
        let camera = says("MRFProperties", turning);
        assert!(up(&camera)[2] > 0.9, "{:?}", up(&camera));
        let (right, upwards, towards) = camera.basis();
        for (a, b) in cross(right, upwards).iter().zip(towards) {
            assert!((a - b).abs() < 1.0e-6);
        }
        // The weight says it better, and a file that cannot be read says nothing.
        assert!(up(&says("g", "value (0 -9.81 0);"))[1] > 0.9);
        assert!(up(&says("g", "value (0 0 -9.81);"))[2] > 0.9);
        std::fs::remove_file(dir.path().join("constant/g")).unwrap();
        assert!(up(&says("MRFProperties", "rotor { axis"))[1] > 0.9);
    }

    #[test]
    fn a_surface_goes_where_the_points_of_its_mesh_go() {
        let (still, mut moved) = (read_cube(), read_cube());
        let at = |s: &Surface| Camera::default().outlines(s, [100.0, 100.0], &[]);
        // The points of the cube one unit along x, in the order of the mesh.
        let mut points = vec![[0.0; 3]; still.positions.len()];
        for (p, &i) in still.positions.iter().zip(&still.position_source) {
            points[i as usize] = [p[0] + 1.0, p[1], p[2]];
        }
        moved.place(&points);
        for (now, then) in moved.positions.iter().zip(&still.positions) {
            assert_eq!(*now, [then[0] + 1.0, then[1], then[2]]);
        }
        assert_eq!((moved.centre, moved.radius), (still.centre, still.radius));
        assert_ne!(at(&moved), at(&still));
    }

    #[test]
    fn each_triangle_knows_its_face_counted_from_the_start_of_its_patch() {
        let surface = read_cube();
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        };
        let mut faces: Vec<Vec<usize>> = vec![Vec::new(); 2];
        for t in camera.project(&surface, [100.0, 100.0], &[]) {
            faces[t.patch].push(t.face);
        }
        for list in &mut faces {
            list.sort_unstable();
        }
        // Two triangles for each of the two faces of `sides` and each of the four of `rest`,
        // and `rest` starts at mesh face 2 but its first face is face 0 of the patch.
        assert_eq!(faces[0], [0, 0, 1, 1]);
        assert_eq!(faces[1], [0, 0, 1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn a_flat_surface_is_first_seen_face_on_and_a_solid_from_a_corner() {
        let cube = read_cube();
        assert_eq!(Camera::fit(&cube), Camera::default());
        let flat = Surface {
            extent: [10.0, 4.0, 0.1],
            ..Surface::default()
        };
        let camera = Camera::fit(&flat);
        assert_eq!((camera.yaw, camera.pitch), (0.0, 0.0));
    }

    #[test]
    fn the_nearest_triangles_come_last_and_a_hidden_patch_is_left_out() {
        let surface = read_cube();
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        };
        let all = camera.project(&surface, [100.0, 100.0], &[true, true]);
        // The side walls are edge on, the front and back faces face the viewer.
        assert_eq!(all.len(), 12);
        assert!(all.windows(2).all(|w| w[0].depth <= w[1].depth));
        let facing: Vec<f32> = all.iter().map(|t| t.light).collect();
        assert!(facing.iter().any(|&l| (l - 1.0).abs() < 1e-6));
        let only_sides = camera.project(&surface, [100.0, 100.0], &[true, false]);
        assert_eq!(only_sides.len(), 4);
        assert!(only_sides.iter().all(|t| t.patch == 0));
    }

    #[test]
    fn looking_near_a_point_puts_it_in_the_middle_at_the_size_asked_for() {
        let surface = read_cube();
        for mut camera in [Camera::default(), Camera::fit(&surface)] {
            camera.zoom_by(3.0);
            let corner = [1.0, 0.0, 1.0];
            camera.look_near(&surface, corner, 0.25);
            let [x, y] = camera.pixel_projection(&surface, [200.0, 100.0])(&corner);
            assert!((x - 100.0).abs() < 1e-2 && (y - 50.0).abs() < 1e-2);
            // The cube is 1 wide, so a quarter of it across is a zoom of four.
            assert!((camera.zoom - 4.0).abs() < 1e-4);
            let before = camera;
            camera.look_near(&surface, corner, 0.0);
            camera.look_near(&surface, [f32::NAN, 0.0, 0.0], 1.0);
            assert_eq!(camera, before);
        }
    }

    #[test]
    fn the_picture_is_centred_and_fits_its_view() {
        let surface = read_cube();
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        };
        let triangles = camera.project(&surface, [200.0, 100.0], &[]);
        let xs: Vec<f32> = triangles
            .iter()
            .flat_map(|t| t.points.map(|p| p[0]))
            .collect();
        let ys: Vec<f32> = triangles
            .iter()
            .flat_map(|t| t.points.map(|p| p[1]))
            .collect();
        let span = |v: &[f32]| {
            (
                v.iter().copied().fold(f32::INFINITY, f32::min),
                v.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            )
        };
        let (x0, x1) = span(&xs);
        let (y0, y1) = span(&ys);
        assert!(((x0 + x1) / 2.0 - 100.0).abs() < 1e-3);
        assert!(((y0 + y1) / 2.0 - 50.0).abs() < 1e-3);
        // The shorter side of the view holds the cube, with a margin.
        assert!(y1 - y0 < 100.0 && y1 - y0 > 80.0);
    }

    #[test]
    fn a_cut_takes_away_what_is_between_the_plane_and_the_viewer() {
        let surface = read_cube();
        let size = [100.0, 100.0];
        let face_on = Camera {
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        };
        assert_eq!(face_on.project(&surface, size, &[]).len(), 12);
        let cut = Some(Cut {
            axis: 2,
            offset: 0.5,
        });
        // Seen from +z, the half above the plane goes: the top face and half of each side.
        let from_front = Camera { cut, ..face_on };
        assert_eq!(from_front.project(&surface, size, &[]).len(), 6);
        assert!(
            from_front.outlines(&surface, size, &[]).len()
                < face_on.outlines(&surface, size, &[]).len()
        );
        assert!(
            from_front.borders(&surface, size, &[]).len()
                < face_on.borders(&surface, size, &[]).len()
        );
        // Seen from behind, the half below it goes instead, and the other half stays.
        let from_back = Camera {
            yaw: std::f32::consts::PI,
            ..from_front
        };
        assert_eq!(from_back.project(&surface, size, &[]).len(), 6);
        // A plane across an axis that is not one cuts nothing.
        let nothing = Camera {
            cut: Some(Cut {
                axis: 3,
                offset: 0.5,
            }),
            ..face_on
        };
        assert_eq!(nothing.project(&surface, size, &[]).len(), 12);
    }

    #[test]
    fn the_outlines_are_the_edges_of_the_faces() {
        let surface = read_cube();
        let lines = Camera::default().outlines(&surface, [100.0, 100.0], &[]);
        assert_eq!(lines.len(), 24);
        assert_eq!(
            Camera::default()
                .outlines(&surface, [100.0, 100.0], &[false, true])
                .len(),
            16
        );
    }

    #[test]
    fn the_border_of_a_patch_is_the_edges_only_one_of_its_faces_has() {
        let surface = read_cube();
        let camera = Camera::default();
        let borders = camera.borders(&surface, [100.0, 100.0], &[]);
        // Two opposite faces: eight edges, none shared. Four faces around: the ring's
        // eight outer edges, since the four edges between neighbours are shared.
        let of = |patch: usize| borders.iter().filter(|(_, p)| *p == patch).count();
        assert_eq!((of(0), of(1)), (8, 8));
        let hidden = camera.borders(&surface, [100.0, 100.0], &[false, true]);
        assert!(hidden.iter().all(|(_, p)| *p == 1));
    }

    #[test]
    fn the_camera_turns_and_zooms_within_its_limits() {
        let mut camera = Camera::default();
        camera.orbit(0.0, 100.0);
        assert_eq!(camera.pitch, MAX_PITCH);
        camera.orbit(-0.1, -300.0);
        assert_eq!(camera.pitch, -MAX_PITCH);
        assert!((0.0..std::f32::consts::TAU).contains(&camera.yaw));
        camera.zoom_by(f32::NAN);
        camera.zoom_by(-2.0);
        assert_eq!(camera.zoom, 1.0);
        camera.zoom_by(1e9);
        assert_eq!(camera.zoom, 500.0);
    }

    #[test]
    fn a_broken_mesh_gives_a_surface_without_the_broken_faces() {
        let dir = tempfile::tempdir().unwrap();
        cube(dir.path());
        // A face that names a point that is not there, and a patch that runs past the faces.
        write(
            dir.path(),
            "faces",
            "6(4(0 4 7 99)4(1 2 6 5)4(0 1 5 4)4(3 7 6 2)4(0 3 2 1)4(4 5 6 7))",
        );
        write(
            dir.path(),
            "boundary",
            "1(all{type patch;nFaces 400;startFace 0;})",
        );
        let surface = Surface::read(dir.path()).unwrap();
        assert_eq!(surface.face_count(), 5);
        assert_eq!(surface.patches.first().map(|p| p.faces), Some(5));
        let camera = Camera::default();
        assert_eq!(camera.project(&surface, [0.0, 0.0], &[]).len(), 10);
    }

    #[test]
    fn a_case_without_a_mesh_says_so() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Surface::read(dir.path()).is_err());
    }
}
