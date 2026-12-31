//! Prism layers over the wall: thin cells stacked on the body, each as wide as a wall face, so the
//! first cell is small enough for a wall function (or the boundary layer itself) to work on.
//!
//! The wall points are moved out along their normals to the far side of the stack, so the cells
//! that touched the wall now touch the top of the stack, and the room between is filled with
//! `count` cells per wall face. The stack is never thicker than a fraction of the cell it grows
//! out of, and when the result has an inverted cell the stack is made thinner there and tried
//! again; where even a thin one does not fit there is none, and the stack around tapers off.
//! The method (extrude the wall layer by layer, with a limit from the neighbouring cells) is the
//! usual one for layer addition; it is written here from that description.

use std::collections::{HashMap, HashSet};

use vortia_core::Vec3;
use vortia_foamfile::{FaceList, RawPatch, RawPolyMesh};

use crate::check::{SKEW_THRESHOLD, face_skewness};
use crate::error::{MeshError, Result};
use crate::geometry::MeshGeometry;
use crate::polymesh::PolyMesh;

/// The most layers asked for.
pub const MAX_LAYERS: usize = 20;

type P = [f64; 3];
/// The wall faces on each side of an edge: the face, and the edge's ends as that face runs them.
type EdgeFaces = HashMap<(usize, usize), Vec<(usize, usize, usize)>>;

/// The layers to grow on the wall.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerSpec {
    /// How many cells deep.
    pub count: usize,
    /// The thickness of the layer on the wall, in metres.
    pub first: f64,
    /// How much thicker each layer is than the one under it (1 for all alike).
    pub ratio: f64,
    /// The stack is at most this fraction of the size of the wall face it grows out of.
    pub reach: f64,
}

impl LayerSpec {
    /// The thickness of the whole stack, when it is not limited.
    pub fn thickness(&self) -> f64 {
        (0..self.count)
            .map(|k| self.first * self.ratio.powi(k as i32))
            .sum()
    }
}

/// What the layers did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerStats {
    /// The cells added.
    pub cells: usize,
    /// The thickness asked for, and the mean over the wall points that came out.
    pub wanted: f64,
    pub mean: f64,
    /// The wall points whose stack had to be thinner than asked.
    pub thinned: usize,
    /// How many times the stack was made thinner because a cell had turned inside out.
    pub rounds: usize,
    /// The wall faces left without layers, because not even thin ones fit there.
    pub bare: usize,
}

fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(MeshError::Invalid(message.into()))
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: P, s: f64) -> P {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn p3(v: Vec3) -> P {
    [v.x, v.y, v.z]
}

fn check_spec(spec: &LayerSpec) -> Result<()> {
    if spec.count == 0 || spec.count > MAX_LAYERS {
        return bad(format!("between 1 and {MAX_LAYERS} layers can be grown"));
    }
    if !(spec.first.is_finite() && spec.first > 0.0) {
        return bad("the first layer needs a thickness above zero");
    }
    if !(spec.ratio.is_finite() && (1.0..=3.0).contains(&spec.ratio)) {
        return bad("each layer is 1 to 3 times as thick as the one under it");
    }
    if !(spec.reach.is_finite() && spec.reach > 0.0 && spec.reach <= 0.9) {
        return bad("the stack may be up to 0.9 of the cell it grows out of, above zero");
    }
    Ok(())
}

/// The area vector of a ring, along its right-hand normal (the sum of the triangles round the
/// average point, correct for a face that is not flat).
fn area_vector(ring: &[usize], pts: &[P]) -> P {
    let at = |i: usize| pts.get(i).copied().unwrap_or_default();
    let mut mean = [0.0; 3];
    for &i in ring {
        mean = add(mean, at(i));
    }
    let mean = scale(mean, 1.0 / ring.len().max(1) as f64);
    let mut sum = [0.0; 3];
    for (k, &i) in ring.iter().enumerate() {
        let next = ring.get(k + 1).or(ring.first()).copied().unwrap_or(i);
        sum = add(sum, cross(sub(at(i), mean), sub(at(next), mean)));
    }
    scale(sum, 0.5)
}

/// A face to write: its points, the cell that owns it, the one across it (none on the boundary)
/// and the patch it belongs to (none inside).
struct Made {
    ring: Vec<usize>,
    owner: usize,
    neighbour: Option<usize>,
    patch: Option<usize>,
}

/// Grows the layers described by `spec` on the patch `wall` of `mesh`. The mesh is left as it
/// was when this refuses. A wall that does not close on itself (every edge between exactly two
/// of its faces) cannot be layered.
pub fn add_layers(mesh: &mut RawPolyMesh, wall: &str, spec: &LayerSpec) -> Result<LayerStats> {
    grow(mesh, &[wall], spec, false)
}

/// Grows the layers on the patches `walls` together. Where the walls end at another patch (an
/// inlet, an outlet, a symmetry plane) the layers end on it too: the points of its rim move
/// along that patch, and the ends of the layers become faces of it.
pub fn add_open_layers(
    mesh: &mut RawPolyMesh,
    walls: &[&str],
    spec: &LayerSpec,
) -> Result<LayerStats> {
    grow(mesh, walls, spec, true)
}

/// The patches other than the walls that touch each wall point, with the way each one faces.
fn rims(
    mesh: &RawPolyMesh,
    pts: &[P],
    wall_patches: &[usize],
    on_wall: &HashMap<usize, P>,
) -> HashMap<usize, Vec<(usize, P)>> {
    let mut rims: HashMap<usize, Vec<(usize, P)>> = HashMap::new();
    for (q, patch) in mesh.patches.iter().enumerate() {
        if wall_patches.contains(&q) {
            continue;
        }
        for f in patch.start_face..patch.start_face + patch.n_faces {
            let ring = mesh.faces.face(f);
            let s = area_vector(ring, pts);
            for p in ring.iter().filter(|p| on_wall.contains_key(p)) {
                let list = rims.entry(*p).or_default();
                match list.iter_mut().find(|(other, _)| *other == q) {
                    Some((_, sum)) => *sum = add(*sum, s),
                    None => list.push((q, s)),
                }
            }
        }
    }
    for (_, n) in rims.values_mut().flatten() {
        *n = scale(*n, 1.0 / norm(*n).max(f64::MIN_POSITIVE));
    }
    rims
}

/// The way a wall point moves when it is also on other patches: the wall's normal `n` without
/// what would take it off them, stretched so the stack stays as thick measured from the wall.
/// `None` when nothing is left to move along (the wall lies along the patch).
fn along(n: P, patches: &[(usize, P)]) -> Option<P> {
    let mut d = n;
    let mut taken: Vec<P> = Vec::new();
    for &(_, q) in patches {
        // The patch's normal without the parts already taken out.
        let mut u = q;
        for &t in &taken {
            u = sub(u, scale(t, dot(u, t)));
        }
        let length = norm(u);
        if length < 0.1 {
            continue;
        }
        let u = scale(u, 1.0 / length);
        d = sub(d, scale(u, dot(d, u)));
        taken.push(u);
    }
    let length = norm(d);
    if length < 0.2 {
        return None;
    }
    // d·n = |d|², so a step of d/|d|² has the length 1 along n.
    Some(scale(d, 1.0 / (length * length).max(0.5 * length)))
}

/// Turns the normals of the wall points towards those of their neighbours, so that the sides of
/// the stack over a short edge do not cross, and then away from any face of the wall they would
/// graze.
fn smooth_normals(
    mesh: &RawPolyMesh,
    pts: &[P],
    wall_faces: &[usize],
    normal: &mut HashMap<usize, P>,
) {
    let mut near: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut faces: HashMap<usize, Vec<P>> = HashMap::new();
    for &f in wall_faces {
        let ring = mesh.faces.face(f);
        let s = area_vector(ring, pts);
        let n = scale(s, -1.0 / norm(s).max(f64::MIN_POSITIVE));
        for (k, &a) in ring.iter().enumerate() {
            let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
            faces.entry(a).or_default().push(n);
            for (p, q) in [(a, b), (b, a)] {
                let list = near.entry(p).or_default();
                if !list.contains(&q) {
                    list.push(q);
                }
            }
        }
    }
    let unit = |n: P| scale(n, 1.0 / norm(n).max(f64::MIN_POSITIVE));
    for _ in 0..4 {
        let mut next = HashMap::with_capacity(normal.len());
        for (&p, &n) in normal.iter() {
            let neighbours = near.get(&p).map(Vec::as_slice).unwrap_or_default();
            let mut sum = [0.0; 3];
            for q in neighbours {
                sum = add(sum, normal.get(q).copied().unwrap_or(n));
            }
            let mut m = unit(add(n, scale(sum, 1.0 / neighbours.len().max(1) as f64)));
            for _ in 0..8 {
                // The face it leans over the most.
                let Some((lean, face)) = faces
                    .get(&p)
                    .into_iter()
                    .flatten()
                    .map(|f| (dot(*f, m), *f))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .filter(|(lean, _)| *lean < 0.35)
                else {
                    break;
                };
                m = unit(add(m, scale(face, 0.4 - lean)));
            }
            next.insert(p, m);
        }
        *normal = next;
    }
}

fn grow(
    mesh: &mut RawPolyMesh,
    walls: &[&str],
    spec: &LayerSpec,
    open: bool,
) -> Result<LayerStats> {
    check_spec(spec)?;
    let mut wall_patches = Vec::new();
    let mut wall_faces: Vec<usize> = Vec::new();
    for wall in walls {
        let Some(index) = mesh.patches.iter().position(|p| p.name == *wall) else {
            return bad(format!("the mesh has no patch '{wall}' to grow layers on"));
        };
        let Some(patch) = mesh.patches.get(index) else {
            return bad("the wall patch is missing");
        };
        if patch.n_faces == 0 {
            return bad(format!("the patch '{wall}' has no faces"));
        }
        wall_faces.extend(patch.start_face..patch.start_face + patch.n_faces);
        wall_patches.push(index);
    }
    if wall_faces.is_empty() {
        return bad("there is no wall to grow layers on");
    }
    let pts: Vec<P> = mesh.points.iter().map(|&v| p3(v)).collect();

    // The wall points, their normals (towards the fluid) and the size of the faces they are on.
    let mut normal: HashMap<usize, P> = HashMap::new();
    let mut room: HashMap<usize, f64> = HashMap::new();
    for &f in &wall_faces {
        let ring = mesh.faces.face(f);
        let s = area_vector(ring, &pts);
        let size = norm(s).sqrt();
        for &p in ring {
            let n = normal.entry(p).or_insert([0.0; 3]);
            // The wall face points out of the fluid, into the body.
            *n = sub(*n, s);
            let r = room.entry(p).or_insert(f64::INFINITY);
            *r = r.min(size);
        }
    }
    for (p, n) in &mut normal {
        let length = norm(*n);
        if !(length.is_finite() && length > 0.0) {
            return bad(format!("point {p} of the wall has no normal"));
        }
        *n = scale(*n, 1.0 / length);
    }

    // The edges of the wall: each between two of its faces, which is what makes the sides of the
    // stack.
    let mut edges: EdgeFaces = HashMap::new();
    for (index, &f) in wall_faces.iter().enumerate() {
        let ring = mesh.faces.face(f);
        for (k, &a) in ring.iter().enumerate() {
            let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
            edges
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push((index, a, b));
        }
    }
    // An edge with one wall face is the rim of the wall, with a face of another patch across it.
    let mut rim: HashMap<(usize, usize), usize> = HashMap::new();
    if open {
        for (q, patch) in mesh.patches.iter().enumerate() {
            if wall_patches.contains(&q) {
                continue;
            }
            for f in patch.start_face..patch.start_face + patch.n_faces {
                let ring = mesh.faces.face(f);
                for (k, &a) in ring.iter().enumerate() {
                    let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
                    let edge = (a.min(b), a.max(b));
                    if edges.get(&edge).is_some_and(|s| s.len() == 1) {
                        rim.insert(edge, q);
                    }
                }
            }
        }
        smooth_normals(mesh, &pts, &wall_faces, &mut normal);
        let rims = rims(mesh, &pts, &wall_patches, &normal);
        for (p, patches) in &rims {
            let Some(n) = normal.get_mut(p) else { continue };
            match along(*n, patches) {
                Some(d) => *n = d,
                // The wall runs along the other patch: there is no way for a stack to go.
                None => {
                    room.insert(*p, 0.0);
                }
            }
        }
    }
    if let Some(((a, b), sides)) = edges
        .iter()
        .find(|(e, s)| s.len() != 2 && !(s.len() == 1 && rim.contains_key(*e)))
    {
        return bad(format!(
            "the wall does not close on itself: the edge between points {a} and {b} has {} \
             faces of the wall, not two",
            sides.len()
        ));
    }

    // How much of the stack each point may have, smoothed so that neighbours do not differ much.
    let wanted = spec.thickness();
    let mut fraction: HashMap<usize, f64> = normal
        .keys()
        .map(|&p| {
            let allowed = spec.reach * room.get(&p).copied().unwrap_or(0.0);
            (p, (allowed / wanted).min(1.0))
        })
        .collect();
    let near: Vec<(usize, usize)> = edges.keys().copied().collect();
    for _ in 0..3 {
        let mut next = fraction.clone();
        for &(a, b) in &near {
            let (Some(&fa), Some(&fb)) = (fraction.get(&a), fraction.get(&b)) else {
                continue;
            };
            if let Some(x) = next.get_mut(&a) {
                *x = x.min(0.5 * (fa + fb) + 0.25 * (fa - fb).abs().min(fa));
            }
            if let Some(x) = next.get_mut(&b) {
                *x = x.min(0.5 * (fa + fb) + 0.25 * (fa - fb).abs().min(fb));
            }
        }
        fraction = next;
    }

    let spread = open.then(|| Spread::new(mesh, &pts, &wall_patches, &normal));

    // Try the stack; where a cell turns inside out make it thinner, and try again. One too thin
    // to be of use is left out, and with none left the mesh is as it was.
    let thin = |fraction: &mut HashMap<usize, f64>, points: &HashSet<usize>| {
        for p in points {
            if let Some(f) = fraction.get_mut(p) {
                *f = if *f < THINNEST { 0.0 } else { *f * 0.6 };
            }
        }
        // No steep steps from one point to the next.
        for _ in 0..3 {
            for &(a, b) in &near {
                let at = |p: &usize| fraction.get(p).copied().unwrap_or(0.0);
                let (fa, fb) = (at(&a), at(&b));
                fraction.insert(a, fa.min(fb + STEEPEST));
                fraction.insert(b, fb.min(fa + STEEPEST));
            }
        }
    };
    for round in 0..ROUNDS {
        let (built, stats, source) = {
            let moved = spread
                .as_ref()
                .map(|s| s.moved(mesh, &normal, &fraction, wanted));
            let base = moved.as_ref().unwrap_or(mesh);
            build(base, &wall_faces, &rim, &normal, &fraction, spec)?
        };
        let poor = poor_points(&built, open);
        if poor.is_empty() {
            if 2 * stats.bare > wall_faces.len() {
                break;
            }
            let thinned = fraction.values().filter(|&&f| f < 0.999).count();
            let mean = fraction.values().sum::<f64>() / fraction.len().max(1) as f64;
            *mesh = built;
            return Ok(LayerStats {
                thinned,
                mean: mean * wanted,
                wanted,
                rounds: round,
                ..stats
            });
        }
        let mut points: HashSet<usize> =
            poor.iter().filter_map(|p| source.get(p).copied()).collect();
        // Cells away from the wall that give way to the stack: all of it gives a little.
        if points.is_empty() {
            points.extend(fraction.keys());
        }
        // Every few rounds the neighbours give way too.
        if round % 3 == 2 {
            let wider: Vec<usize> = edges
                .keys()
                .filter(|(a, b)| points.contains(a) != points.contains(b))
                .flat_map(|&(a, b)| [a, b])
                .collect();
            points.extend(wider);
        }
        thin(&mut fraction, &points);
    }
    bad(
        "the layers do not fit on most of the wall: cells turn inside out however thin the stack \
         is. Ask for thinner layers or refine the surface",
    )
}

/// How the cells behind the stack make room for it: the move of the wall points is spread into
/// the mesh, less and less with the distance, so many cells give a little instead of the first
/// one giving all.
struct Spread {
    /// The points next to each point, along the sides of the faces.
    near: Vec<Vec<usize>>,
    /// The directions a point on another patch must not move in, one per patch it is on.
    held: HashMap<usize, Vec<P>>,
}

/// The sweeps that spread the move, and what each keeps of it.
const SPREAD_SWEEPS: usize = 40;
const SPREAD_KEPT: f64 = 0.95;

impl Spread {
    fn new(
        mesh: &RawPolyMesh,
        pts: &[P],
        wall_patches: &[usize],
        normal: &HashMap<usize, P>,
    ) -> Self {
        let mut near: Vec<Vec<usize>> = vec![Vec::new(); pts.len()];
        for f in 0..mesh.faces.len() {
            let ring = mesh.faces.face(f);
            for (k, &a) in ring.iter().enumerate() {
                let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
                for (p, q) in [(a, b), (b, a)] {
                    if let Some(l) = near.get_mut(p)
                        && !l.contains(&q)
                    {
                        l.push(q);
                    }
                }
            }
        }
        let mut held: HashMap<usize, Vec<P>> = HashMap::new();
        for (q, patch) in mesh.patches.iter().enumerate() {
            if wall_patches.contains(&q) {
                continue;
            }
            let mut on: HashMap<usize, P> = HashMap::new();
            for f in patch.start_face..patch.start_face + patch.n_faces {
                let ring = mesh.faces.face(f);
                let s = area_vector(ring, pts);
                for p in ring.iter().filter(|p| !normal.contains_key(p)) {
                    let n = on.entry(*p).or_insert([0.0; 3]);
                    *n = add(*n, s);
                }
            }
            for (p, n) in on {
                // Square to the directions already held.
                let list = held.entry(p).or_default();
                let mut n = scale(n, 1.0 / norm(n).max(f64::MIN_POSITIVE));
                for h in list.iter() {
                    n = sub(n, scale(*h, dot(n, *h)));
                }
                let length = norm(n);
                if length > 0.1 {
                    list.push(scale(n, 1.0 / length));
                }
            }
        }
        Self { near, held }
    }

    /// The mesh with every point but the wall's moved to make room for the stack.
    fn moved(
        &self,
        mesh: &RawPolyMesh,
        normal: &HashMap<usize, P>,
        fraction: &HashMap<usize, f64>,
        wanted: f64,
    ) -> RawPolyMesh {
        let mut shift = vec![[0.0; 3]; mesh.points.len()];
        for (p, n) in normal {
            if let Some(s) = shift.get_mut(*p) {
                *s = scale(*n, wanted * fraction.get(p).copied().unwrap_or(0.0));
            }
        }
        for _ in 0..SPREAD_SWEEPS {
            let mut next = shift.clone();
            for (p, near) in self.near.iter().enumerate() {
                if near.is_empty() || normal.contains_key(&p) {
                    continue;
                }
                let sum = near.iter().fold([0.0; 3], |sum, &q| {
                    add(sum, shift.get(q).copied().unwrap_or_default())
                });
                let mut s = scale(sum, SPREAD_KEPT / near.len() as f64);
                for h in self.held.get(&p).into_iter().flatten() {
                    s = sub(s, scale(*h, dot(s, *h)));
                }
                if let Some(x) = next.get_mut(p) {
                    *x = s;
                }
            }
            shift = next;
        }
        let mut out = mesh.clone();
        for (p, x) in out.points.iter_mut().enumerate() {
            if !normal.contains_key(&p)
                && let Some(s) = shift.get(p)
            {
                *x = Vec3::new(x.x + s[0], x.y + s[1], x.z + s[2]);
            }
        }
        out
    }
}

/// How many times the stack is made thinner where it does not fit.
const ROUNDS: usize = 40;
/// The least fraction of the stack asked for that is worth having.
const THINNEST: f64 = 0.1;
/// The most the fraction may differ between two neighbours once the stack is made thinner.
const STEEPEST: f64 = 0.4;

/// The angle, in degrees, between a face and the line through the cells at its sides past which
/// the layers of an open wall give way.
const STEEPEST_ANGLE: f64 = 75.0;

/// The points of the cells turned inside out (no volume, or a face that points into them). With
/// `strict`, of those a solver has a hard time with too: steep or skew faces.
fn poor_points(raw: &RawPolyMesh, strict: bool) -> HashSet<usize> {
    let Ok(mesh) = PolyMesh::from_raw(raw.clone()) else {
        return (0..raw.points.len()).collect();
    };
    let geometry = MeshGeometry::compute(&mesh);
    let mut poor = HashSet::new();
    let bad_cell: Vec<bool> = geometry
        .cell_volumes
        .iter()
        .map(|v| !(v.is_finite() && *v > 0.0))
        .collect();
    let bad = |c: usize| bad_cell.get(c).copied().unwrap_or(true);
    let steep = STEEPEST_ANGLE.to_radians().cos();
    for (f, (&area, &centre)) in geometry
        .face_areas
        .iter()
        .zip(&geometry.face_centres)
        .enumerate()
    {
        let Some(&owner) = mesh.owner().get(f) else {
            continue;
        };
        let across = mesh.neighbour().get(f).copied();
        let at = |c: usize| geometry.cell_centres.get(c).copied().unwrap_or_default();
        let wrong = bad(owner)
            || across.is_some_and(bad)
            || area.dot(centre - at(owner)) <= 0.0
            || across.is_some_and(|n| area.dot(at(n) - centre) <= 0.0)
            || strict
                && (across.is_some_and(|n| {
                    let d = at(n) - at(owner);
                    d.dot(area) < steep * d.norm() * area.norm()
                }) || face_skewness(&mesh, f, area, centre, at(owner), across.map(at))
                    > SKEW_THRESHOLD);
        if wrong {
            poor.extend(mesh.faces().face(f).iter().copied());
        }
    }
    poor
}

/// The mesh with the stack, `fraction` of the thickness asked for at each wall point, and the wall
/// point each point of the stack came from.
type Built = (RawPolyMesh, LayerStats, HashMap<usize, usize>);

fn build(
    mesh: &RawPolyMesh,
    wall_faces: &[usize],
    rim: &HashMap<(usize, usize), usize>,
    normal: &HashMap<usize, P>,
    fraction: &HashMap<usize, f64>,
    spec: &LayerSpec,
) -> Result<Built> {
    let n_old_cells = mesh
        .owner
        .iter()
        .chain(&mesh.neighbour)
        .max()
        .map_or(0, |m| m + 1);
    let layers = spec.count;

    // Where each wall point is at each level: 0 is the wall, `layers` the far side of the stack.
    let mut points: Vec<Vec3> = mesh.points.clone();
    let mut level: HashMap<(usize, usize), usize> = HashMap::new();
    let mut depth = vec![0.0; layers + 1];
    let mut so_far = 0.0;
    for (k, d) in depth.iter_mut().enumerate().skip(1) {
        so_far += spec.first * spec.ratio.powi(k as i32 - 1);
        *d = so_far;
    }
    let mut keys: Vec<usize> = normal.keys().copied().collect();
    keys.sort_unstable();
    for &p in &keys {
        let (Some(n), Some(f), Some(&origin)) =
            (normal.get(&p), fraction.get(&p), mesh.points.get(p))
        else {
            continue;
        };
        level.insert((p, 0), p);
        if *f <= 0.0 {
            continue;
        }
        for (k, &d) in depth.iter().enumerate().skip(1) {
            let at = d * f;
            let moved = Vec3::new(
                origin.x + n[0] * at,
                origin.y + n[1] * at,
                origin.z + n[2] * at,
            );
            level.insert((p, k), points.len());
            points.push(moved);
        }
    }
    let patch_of = |f: usize| {
        mesh.patches
            .iter()
            .position(|q| f >= q.start_face && f < q.start_face + q.n_faces)
    };
    // A point without a stack is the same one at every level.
    let on_level = |p: usize, k: usize| level.get(&(p, k)).copied().unwrap_or(p);
    let raised = |p: usize| level.contains_key(&(p, layers));

    let mut faces: Vec<Made> = Vec::new();
    let wall_set: std::collections::HashSet<usize> = wall_faces.iter().copied().collect();
    // Every face that is not on the wall now meets the far side of the stack.
    for f in 0..mesh.faces.len() {
        if wall_set.contains(&f) {
            continue;
        }
        let ring: Vec<usize> = mesh
            .faces
            .face(f)
            .iter()
            .map(|&p| on_level(p, layers))
            .collect();
        let patch = patch_of(f);
        faces.push(Made {
            ring,
            owner: mesh.owner.get(f).copied().unwrap_or(0),
            neighbour: mesh.neighbour.get(f).copied(),
            patch,
        });
    }

    // The cell of wall face `index` at layer `k` (1 on the wall). A face none of whose points has
    // a stack has no cells and stays the wall of the cell it was on.
    let mut stacks = 0;
    let stack_of: Vec<Option<usize>> = wall_faces
        .iter()
        .map(|&f| {
            let any = mesh.faces.face(f).iter().any(|&p| raised(p));
            any.then(|| {
                stacks += 1;
                stacks - 1
            })
        })
        .collect();
    let cell = |index: usize, k: usize| {
        let stack = stack_of.get(index).copied().flatten().unwrap_or(0);
        n_old_cells + stack * layers + (k - 1)
    };
    for (index, &f) in wall_faces.iter().enumerate() {
        let ring = mesh.faces.face(f);
        let owner = mesh.owner.get(f).copied().unwrap_or(0);
        let at_level = |k: usize| -> Vec<usize> { ring.iter().map(|&p| on_level(p, k)).collect() };
        if stack_of.get(index).copied().flatten().is_none() {
            faces.push(Made {
                ring: ring.to_vec(),
                owner,
                neighbour: None,
                patch: patch_of(f),
            });
            continue;
        }
        // On the wall, outward from the first cell.
        faces.push(Made {
            ring: at_level(0),
            owner: cell(index, 1),
            neighbour: None,
            patch: patch_of(f),
        });
        // Between two layers, from the lower one up.
        for k in 1..layers {
            let mut up = at_level(k);
            up.reverse();
            faces.push(Made {
                ring: up,
                owner: cell(index, k),
                neighbour: Some(cell(index, k + 1)),
                patch: None,
            });
        }
        // The top of the stack, against the cell the wall face belonged to.
        faces.push(Made {
            ring: at_level(layers),
            owner,
            neighbour: Some(cell(index, layers)),
            patch: None,
        });
    }
    // The sides: one quad per edge of the wall and layer, between the cells of the two faces.
    let mut sides: EdgeFaces = HashMap::new();
    for (index, &f) in wall_faces.iter().enumerate() {
        let ring = mesh.faces.face(f);
        for (k, &a) in ring.iter().enumerate() {
            let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
            sides
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push((index, a, b));
        }
    }
    let mut ordered: Vec<_> = sides.into_iter().collect();
    ordered.sort_unstable_by_key(|(edge, _)| *edge);
    for (edge, pair) in ordered {
        let Some(&(first, a, b)) = pair.first() else {
            continue;
        };
        let second = pair.get(1).map(|&(second, _, _)| second);
        let end = rim.get(&edge).copied();
        if (second.is_none() && end.is_none()) || !(raised(a) || raised(b)) {
            continue;
        }
        for k in 1..=layers {
            // The wall face runs a to b seen from the body, so its cell's side runs b to a: this
            // ring faces out of the first cell.
            let mut ring = vec![
                on_level(b, k - 1),
                on_level(a, k - 1),
                on_level(a, k),
                on_level(b, k),
            ];
            // A triangle where one end has no stack.
            if ring.first() == ring.last() {
                ring.pop();
            }
            ring.dedup();
            let c1 = cell(first, k);
            faces.push(match second {
                Some(second) => {
                    let c2 = cell(second, k);
                    if c2 < c1 {
                        ring.reverse();
                    }
                    Made {
                        ring,
                        owner: c1.min(c2),
                        neighbour: Some(c1.max(c2)),
                        patch: None,
                    }
                }
                // The end of the layer, on the patch the wall stops at.
                None => Made {
                    ring,
                    owner: c1,
                    neighbour: None,
                    patch: end,
                },
            });
        }
    }

    // Order: internal faces by owner then neighbour, then each patch by owner.
    let n_patches = mesh.patches.len();
    faces.sort_by_key(|f| {
        (
            f.patch.map_or(0, |p| p + 1),
            f.owner,
            f.neighbour.unwrap_or(usize::MAX),
        )
    });
    let mut list = FaceList {
        offsets: vec![0],
        points: Vec::new(),
    };
    let mut owner = Vec::with_capacity(faces.len());
    let mut neighbour = Vec::new();
    let mut counts = vec![0usize; n_patches];
    for face in &faces {
        list.points.extend(&face.ring);
        list.offsets.push(list.points.len());
        owner.push(face.owner);
        match (face.patch, face.neighbour) {
            (None, Some(n)) => neighbour.push(n),
            (Some(p), _) => {
                if let Some(c) = counts.get_mut(p) {
                    *c += 1;
                }
            }
            (None, None) => return bad("an internal face has no cell across it"),
        }
    }
    let mut patches: Vec<RawPatch> = Vec::with_capacity(n_patches);
    let mut next = neighbour.len();
    for (old, &n) in mesh.patches.iter().zip(&counts) {
        patches.push(RawPatch {
            start_face: next,
            n_faces: n,
            ..old.clone()
        });
        next += n;
    }
    let raw = RawPolyMesh {
        points,
        faces: list,
        owner,
        neighbour,
        patches,
        cell_zones: Vec::new(),
        face_zones: Vec::new(),
    };
    let stats = LayerStats {
        cells: stacks * layers,
        bare: wall_faces.len() - stacks,
        ..LayerStats::default()
    };
    let source = level.iter().map(|(&(p, _), &q)| (q, p)).collect();
    Ok((raw, stats, source))
}
