//! Vortia's own unstructured 2D mesher (R3 of `docs/architecture/rust-only.md`): a region
//! bounded by named lines and arcs becomes triangles that respect its boundary, and the triangles
//! become prisms one cell thick, ready for the solvers.
//!
//! The region is a list of closed loops: the first is the outer boundary and the others are
//! holes. Each loop is a chain of [`Segment`]s, each a polyline with the name of the patch its
//! faces will belong to and, if it asks for one, a cell size of its own. Triangle sizes follow
//! the boundary's sizes into the region and grow with the distance from it ([`Options::grading`]),
//! and no angle is smaller than [`Options::min_angle`] (a guarantee Ruppert's refinement gives
//! when the region's own corners are not sharper than about 30°).

mod delaunay;
mod extrude;
mod layers;
mod stack;

use delaunay::{Dt, P, Sizer};
use vortia_foamfile::RawPolyMesh;

use crate::error::{MeshError, Result};

pub use extrude::Extrusion;
pub use layers::Layers;
pub use stack::{Stack, stack};

/// The most boundary points a region may have after its segments are cut into cells.
pub const MAX_BOUNDARY_POINTS: usize = 20_000;

/// The kind of a segment that is not a boundary: a loop of these is a curve inside the region that
/// the cells do not cross, such as the edge of the part that turns. It has no patch in the mesh.
/// It may also go from one corner of the outer boundary to another and not come back.
pub const INNER: &str = "inner";

/// One piece of a loop: a polyline (an arc is a polyline of chords) and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    /// From the start to the end, both included. The end is the next segment's start.
    pub points: Vec<[f64; 2]>,
    /// The patch the faces on this segment belong to.
    pub patch: String,
    /// What the patch is: `patch`, `wall`, `symmetryPlane`, … or [`INNER`].
    pub kind: String,
    /// The size of the cells along this segment, if not the region's.
    pub size: Option<f64>,
}

/// A region of the plane: closed loops of segments, the first the outer boundary, the rest holes
/// or curves inside it ([`INNER`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    pub loops: Vec<Vec<Segment>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The cell size along a segment that gives none, in the region's units.
    pub size: f64,
    /// The largest cell anywhere, far from the boundary.
    pub max_size: f64,
    /// How fast cells may grow with the distance from the boundary: 0.3 is 30 %.
    pub grading: f64,
    /// The smallest angle of a triangle the refinement aims at, in degrees (at most 28).
    pub min_angle: f64,
    /// The most cells the mesh may have.
    pub max_cells: usize,
    pub extrusion: Extrusion,
    /// Prism layers on the walls, if asked for.
    pub layers: Option<Layers>,
    /// Sides of the region that are the same line turned about the origin, whose cells are to meet.
    pub turned: Option<Turned>,
}

/// Two patches of a region, the second the first one turned about the origin: they get the same
/// points, so one can be joined to the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Turned {
    pub patches: [String; 2],
    /// From the first to the second, in radians to the left.
    pub angle: f64,
}

impl Options {
    pub fn new(size: f64, extrusion: Extrusion) -> Self {
        Self {
            size,
            max_size: size * 3.0,
            grading: 0.3,
            min_angle: 20.0,
            max_cells: 2_000_000,
            extrusion,
            layers: None,
            turned: None,
        }
    }
}

fn invalid(message: impl Into<String>) -> MeshError {
    MeshError::Invalid(message.into())
}

fn number(name: &str, v: f64, low: f64, high: f64) -> Result<()> {
    if v.is_finite() && v > low && v <= high {
        Ok(())
    } else {
        Err(invalid(format!(
            "{name} must be a number above {low} and at most {high}, not {v}"
        )))
    }
}

/// The boundary cut into cells: the points, which patch each edge to the next point belongs to,
/// and each point's size.
struct Boundary {
    points: Vec<P>,
    /// `(from, to, patch)`, indices into `points`.
    edges: Vec<(usize, usize, usize)>,
    sizes: Vec<f64>,
    patches: Vec<String>,
    kinds: Vec<String>,
}

fn cut(region: &Region, options: &Options) -> Result<Boundary> {
    let mut patches: Vec<String> = Vec::new();
    let mut kinds: Vec<String> = Vec::new();
    let mut points: Vec<P> = Vec::new();
    let mut sizes: Vec<f64> = Vec::new();
    let mut edges = Vec::new();
    if region.loops.is_empty() {
        return Err(invalid("the region has no outer boundary"));
    }
    for segments in &region.loops {
        if segments.is_empty() {
            return Err(invalid("a loop of the region has no segments"));
        }
        let first = points.len();
        let open = open_curve(segments, options.size);
        let mut loop_sizes = Vec::new();
        let mut patch_of = Vec::new();
        for (i, seg) in segments.iter().enumerate() {
            if seg.points.len() < 2 {
                return Err(invalid("a segment needs at least two points"));
            }
            if seg
                .points
                .iter()
                .any(|p| !(p[0].is_finite() && p[1].is_finite()))
            {
                return Err(invalid("a segment has a point that is not a number"));
            }
            let h = seg.size.unwrap_or(options.size);
            number("a segment's cell size", h, 0.0, f64::MAX)?;
            // Each segment starts where the one before it ended.
            let before = segments
                .get(if i == 0 { segments.len() - 1 } else { i - 1 })
                .and_then(|s| s.points.last());
            if let (Some(a), Some(b)) = (before.filter(|_| i > 0 || !open), seg.points.first()) {
                let gap = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
                if gap > 1e-9 * options.size.max(1e-300) + 1e-9 * h {
                    return Err(invalid(format!(
                        "the segments of a loop must meet end to end: '{}' starts {gap} away from where the one before ends",
                        seg.patch
                    )));
                }
            }
            let patch = match patches.iter().position(|p| *p == seg.patch) {
                Some(p) => p,
                None => {
                    patches.push(seg.patch.clone());
                    kinds.push(seg.kind.clone());
                    patches.len() - 1
                }
            };
            // Lines that are to have the same points must not differ in the last digit.
            let slack = match &options.turned {
                Some(turned) if turned.patches.contains(&seg.patch) => 1.0e-9,
                _ => 0.0,
            };
            for pair in seg.points.windows(2) {
                let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                    continue;
                };
                let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                let n = (length / h - slack).ceil().max(1.0);
                if n > MAX_BOUNDARY_POINTS as f64 {
                    return Err(invalid("the cell size is too small for the boundary"));
                }
                for k in 0..n as usize {
                    let f = k as f64 / n;
                    points.push([a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1])]);
                    loop_sizes.push(h);
                    patch_of.push(patch);
                    if points.len() > MAX_BOUNDARY_POINTS {
                        return Err(invalid("the cell size is too small for the boundary"));
                    }
                }
            }
        }
        let count = points.len() - first;
        if open {
            let ends = [
                points.get(first),
                segments.last().and_then(|s| s.points.last()),
            ];
            let near = |p: &P| {
                (points.iter().take(first))
                    .position(|q| (q[0] - p[0]).hypot(q[1] - p[1]) <= 1e-9 * options.size)
            };
            let [Some(start), Some(end)] = ends.map(|p| p.and_then(near)) else {
                return Err(invalid(
                    "a curve inside the region that is not closed must start and end at corners of its boundary",
                ));
            };
            // Its first point is that corner, and the others move up one place.
            points.remove(first);
            loop_sizes.remove(0);
            let mut at = start;
            for (k, &h) in loop_sizes.iter().enumerate() {
                edges.push((at, first + k, patch_of.get(k).copied().unwrap_or(0)));
                sizes.push(h);
                at = first + k;
            }
            edges.push((at, end, patch_of.last().copied().unwrap_or(0)));
            continue;
        }
        if count < 3 {
            return Err(invalid("a loop of the region needs at least three points"));
        }
        for k in 0..count {
            let next = (k + 1) % count;
            edges.push((
                first + k,
                first + next,
                patch_of.get(k).copied().unwrap_or(0),
            ));
            // A corner is as fine as the finer of the two segments that meet there.
            let before = loop_sizes
                .get(if k == 0 { count - 1 } else { k - 1 })
                .copied()
                .unwrap_or(f64::MAX);
            sizes.push(loop_sizes.get(k).copied().unwrap_or(f64::MAX).min(before));
        }
    }
    Ok(Boundary {
        points,
        edges,
        sizes,
        patches,
        kinds,
    })
}

/// Whether a loop is a curve inside the region that does not end where it starts.
fn open_curve(segments: &[Segment], size: f64) -> bool {
    let first = segments.first().and_then(|s| s.points.first());
    let last = segments.last().and_then(|s| s.points.last());
    segments.iter().all(|s| s.kind == INNER)
        && matches!((first, last), (Some(a), Some(b)) if (a[0] - b[0]).hypot(a[1] - b[1]) > 1e-9 * size)
}

/// The points of the two sides that are the same line turned, each with its other.
fn twins(b: &Boundary, turned: &Turned) -> Result<Vec<(usize, usize)>> {
    let [from, to] = [0, 1].map(|i| {
        let name = turned.patches.get(i);
        let patch = b.patches.iter().position(|p| Some(p) == name);
        let mut of: Vec<usize> = (b.edges.iter())
            .filter(|e| Some(e.2) == patch)
            .flat_map(|e| [e.0, e.1])
            .collect();
        of.sort_unstable();
        of.dedup();
        of
    });
    let at = |i: usize| b.points.get(i).copied().unwrap_or_default();
    let (sin, cos) = turned.angle.sin_cos();
    let mut out = Vec::with_capacity(from.len());
    for &i in &from {
        let [x, y] = at(i);
        let there = [cos * x - sin * y, sin * x + cos * y];
        let near = |&&j: &&usize| {
            let q = at(j);
            (q[0] - there[0]).hypot(q[1] - there[1])
                <= 1e-6 * b.sizes.get(j).copied().unwrap_or(0.0)
        };
        if let Some(&j) = to.iter().find(near) {
            out.push((i, j));
        }
    }
    if out.len() != to.len() || out.len() != from.len() || out.is_empty() {
        let [a, b] = &turned.patches;
        return Err(invalid(format!(
            "the sides '{a}' and '{b}' are not the same line, one turned from the other"
        )));
    }
    Ok(out)
}

/// Whether two boundary edges that share no end cross each other.
fn crossing(a: P, b: P, c: P, d: P) -> bool {
    let o = |p: P, q: P, r: P| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

fn check_simple(b: &Boundary) -> Result<()> {
    let n = b.edges.len();
    for i in 0..n {
        let Some(&(a0, a1, _)) = b.edges.get(i) else {
            continue;
        };
        let (pa, pb) = (
            b.points.get(a0).copied().unwrap_or_default(),
            b.points.get(a1).copied().unwrap_or_default(),
        );
        let (lo_x, hi_x) = (pa[0].min(pb[0]), pa[0].max(pb[0]));
        let (lo_y, hi_y) = (pa[1].min(pb[1]), pa[1].max(pb[1]));
        for j in (i + 1)..n {
            let Some(&(c0, c1, _)) = b.edges.get(j) else {
                continue;
            };
            if [c0, c1].contains(&a0) || [c0, c1].contains(&a1) {
                continue;
            }
            let (pc, pd) = (
                b.points.get(c0).copied().unwrap_or_default(),
                b.points.get(c1).copied().unwrap_or_default(),
            );
            if pc[0].max(pd[0]) < lo_x
                || pc[0].min(pd[0]) > hi_x
                || pc[1].max(pd[1]) < lo_y
                || pc[1].min(pd[1]) > hi_y
            {
                continue;
            }
            if crossing(pa, pb, pc, pd) {
                let name = |k: usize| {
                    b.edges
                        .get(k)
                        .and_then(|e| b.patches.get(e.2))
                        .cloned()
                        .unwrap_or_default()
                };
                return Err(invalid(format!(
                    "the boundary crosses itself, between '{}' and '{}'",
                    name(i),
                    name(j)
                )));
            }
        }
    }
    Ok(())
}

/// A region cut into triangles, for finite-element work: the corners of each triangle
/// counter-clockwise, and the boundary edges with the patch each belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct Triangulation {
    pub points: Vec<[f64; 2]>,
    pub triangles: Vec<[usize; 3]>,
    /// `(a, b, patch)`: an edge on the boundary, between points `a` and `b`, and the index of
    /// its patch in [`Triangulation::patches`].
    pub edges: Vec<(usize, usize, usize)>,
    pub patches: Vec<String>,
}

/// What the meshing steps share: the triangulation in the unit frame and how to get back.
struct Built {
    dt: Dt,
    boundary: Boundary,
    lo: [f64; 2],
    scale: f64,
}

fn build(region: &Region, options: &Options) -> Result<Built> {
    number("the cell size", options.size, 0.0, f64::MAX)?;
    number("the largest cell", options.max_size, 0.0, f64::MAX)?;
    number("the grading", options.grading, 0.0, 10.0)?;
    number("the smallest angle", options.min_angle, 0.0, 28.0)?;
    options.extrusion.validate()?;
    if options.max_cells == 0 || options.max_cells > 20_000_000 {
        return Err(invalid("the most cells is between 1 and 20 million"));
    }
    let boundary = cut(region, options)?;
    check_simple(&boundary)?;

    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &boundary.points {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let scale = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if !(scale.is_finite() && scale > 0.0) {
        return Err(invalid("the region has no size"));
    }
    let to_unit = |p: P| [(p[0] - lo[0]) / scale + 0.1, (p[1] - lo[1]) / scale + 0.1];
    let unit: Vec<P> = boundary.points.iter().map(|&p| to_unit(p)).collect();
    let sized: Vec<(P, f64)> = unit
        .iter()
        .zip(&boundary.sizes)
        .map(|(&p, &s)| (p, s / scale))
        .collect();
    let sizer = Sizer::new(&sized, options.max_size / scale, options.grading);

    let smallest = boundary.sizes.iter().copied().fold(f64::MAX, f64::min) / scale;
    let mut dt = Dt::new(smallest.max(options.size / scale / 4.0));
    let limit = options.max_cells / 2 + boundary.points.len();
    dt.inner = (boundary.kinds.iter().enumerate())
        .filter(|(_, kind)| *kind == INNER)
        .map(|(patch, _)| patch)
        .collect();
    let same = match &options.turned {
        Some(turned) => {
            let place = |name: &String| boundary.patches.iter().position(|p| p == name);
            let same = twins(&boundary, turned)?;
            if let [Some(a), Some(b)] = turned.patches.each_ref().map(place) {
                dt.turned = Some((a, b));
            }
            same
        }
        None => Vec::new(),
    };
    dt.build(&unit, &boundary.edges, &same, limit)?;
    let ratio = 1.0 / (2.0 * options.min_angle.to_radians().sin());
    dt.refine(&sizer, ratio, limit)?;
    Ok(Built {
        dt,
        boundary,
        lo,
        scale,
    })
}

/// Meshes the region: a prism for each triangle, in the order the solver needs, with a patch for
/// each name the segments gave and the patches the extrusion adds.
pub fn mesh(region: &Region, options: &Options) -> Result<RawPolyMesh> {
    if let Some(layers) = &options.layers {
        number("the cell size", options.size, 0.0, f64::MAX)?;
        options.extrusion.validate()?;
        let made = layers::mesh(region, options, layers)?;
        let size = made
            .flat
            .pts
            .iter()
            .flatten()
            .fold(0.0f64, |m, v| m.max(v.abs()));
        return extrude::prisms_flat(
            &made.flat,
            &made.patches,
            &made.kinds,
            &options.extrusion,
            |p| p,
            1e-9 * size.max(1e-300),
            options.max_cells,
        );
    }
    let Built {
        dt,
        boundary,
        lo,
        scale,
    } = build(region, options)?;
    extrude::prisms(
        &dt,
        &boundary.patches,
        &boundary.kinds,
        &options.extrusion,
        |p| [lo[0] + (p[0] - 0.1) * scale, lo[1] + (p[1] - 0.1) * scale],
        1e-9 * scale,
        options.max_cells,
    )
}

/// Meshes the region into triangles only (the extrusion in `options` is not used): the
/// finite-element solvers' mesh, with the boundary edges named by patch.
pub fn triangulate(region: &Region, options: &Options) -> Result<Triangulation> {
    let Built {
        dt,
        boundary,
        lo,
        scale,
    } = build(region, options)?;
    let mut index = vec![usize::MAX; dt.pts.len()];
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut triangles: Vec<[usize; 3]> = Vec::new();
    let mut edges: Vec<(usize, usize, usize)> = Vec::new();
    for t in 0..dt.tris.len() {
        let tri = dt.tri(t);
        if !(tri.alive && tri.inside) {
            continue;
        }
        let mut corner = [0usize; 3];
        for (i, slot) in corner.iter_mut().enumerate() {
            let v = tri.vertex(i);
            if index.get(v).copied() == Some(usize::MAX) {
                let p = dt.pts.get(v).copied().unwrap_or([0.0, 0.0]);
                if let Some(entry) = index.get_mut(v) {
                    *entry = points.len();
                }
                points.push([lo[0] + (p[0] - 0.1) * scale, lo[1] + (p[1] - 0.1) * scale]);
            }
            *slot = index.get(v).copied().unwrap_or(0);
        }
        triangles.push(corner);
        for i in 0..3 {
            let (a, b) = tri.edge(i);
            if let Some(patch) = dt.boundary(a, b) {
                let (ia, ib) = (
                    index.get(a).copied().unwrap_or(0),
                    index.get(b).copied().unwrap_or(0),
                );
                edges.push((ia, ib, patch));
            }
        }
    }
    if triangles.is_empty() {
        return Err(invalid("the boundary does not enclose any area"));
    }
    if triangles.len() > options.max_cells {
        return Err(invalid(format!(
            "the mesh would have {} cells, more than the {} allowed: make the size larger",
            triangles.len(),
            options.max_cells
        )));
    }
    Ok(Triangulation {
        points,
        triangles,
        edges,
        patches: boundary.patches,
    })
}

#[cfg(test)]
mod tests;
