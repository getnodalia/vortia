//! Prism layers on the walls: thin cells stacked off a wall that resolve its boundary layer.
//!
//! The wall is offset into the region by the total thickness of the layers (a mitre at every
//! bend), the rest of the region is meshed with that offset as its boundary, and the layers are
//! built between the wall and the offset, on the very points the interior mesh ended up with
//! there, so the two meshes meet node for node. Each point of the offset is paired with the
//! point of the wall at the same fraction of the same segment; the layer lines join the pairs.
//!
//! A wall may turn by up to about 130° at a vertex, and the offset must not run past the end of
//! a segment that meets the wall: a layer too thick for the geometry is refused, with the reason.

use std::collections::HashMap;

use super::extrude::Flat;
use super::{Options, Region, Segment, invalid, triangulate};
use crate::error::Result;

/// The layers asked for on every `wall` segment.
#[derive(Clone, Debug, PartialEq)]
pub struct Layers {
    /// Thickness of the layer next to the wall, in the region's units.
    pub first: f64,
    /// How much each layer is thicker than the one before: 1.2 is 20 % more.
    pub growth: f64,
    /// How many layers.
    pub count: usize,
}

impl Layers {
    pub(super) fn validate(&self) -> Result<()> {
        if !(self.first.is_finite() && self.first > 0.0) {
            return Err(invalid(format!(
                "the first layer must be a thickness above zero, not {}",
                self.first
            )));
        }
        if !(self.growth.is_finite() && (1.0..=2.0).contains(&self.growth)) {
            return Err(invalid(format!(
                "the layer growth must be between 1 and 2, not {}",
                self.growth
            )));
        }
        if self.count == 0 || self.count > 60 {
            return Err(invalid("the number of layers is between 1 and 60"));
        }
        Ok(())
    }

    /// The distance of each row of points from the wall, the last one being the total thickness.
    pub fn rows(&self) -> Vec<f64> {
        let mut out = vec![0.0];
        let mut h = self.first;
        let mut sum = 0.0;
        for _ in 0..self.count {
            sum += h;
            out.push(sum);
            h *= self.growth;
        }
        out
    }
}

type P = [f64; 2];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P) -> P {
    let l = len(a);
    if l > 0.0 { mul(a, 1.0 / l) } else { a }
}

/// A closed loop as a vertex list, each edge with the segment it came from.
struct Loop {
    v: Vec<P>,
    /// The segment of the edge from `v[i]` to `v[i + 1]`.
    seg: Vec<usize>,
    /// Whether the interior is on the left of the edges' direction.
    body_left: bool,
}

fn turning(v: &[P]) -> f64 {
    let mut sum = 0.0;
    for (i, a) in v.iter().enumerate() {
        let b = v.get((i + 1) % v.len()).copied().unwrap_or(*a);
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum
}

fn to_loop(segments: &[Segment], outer: bool) -> Loop {
    let mut v: Vec<P> = Vec::new();
    let mut seg = Vec::new();
    for (s, segment) in segments.iter().enumerate() {
        for pair in segment.points.windows(2) {
            if let (Some(&a), Some(_)) = (pair.first(), pair.get(1)) {
                v.push(a);
                seg.push(s);
            }
        }
    }
    let body_left = (turning(&v) > 0.0) == outer;
    Loop { v, seg, body_left }
}

/// A run of wall edges: the loop's vertices it touches and its offset.
struct Run {
    /// Indices into the loop's vertices, in order; the first and last are the run's ends.
    vertices: Vec<usize>,
    /// The offset of each of those vertices.
    offset: Vec<P>,
    cyclic: bool,
}

fn inward(l: &Loop, a: P, b: P) -> P {
    let d = unit(sub(b, a));
    let left = [-d[1], d[0]];
    if l.body_left { left } else { mul(left, -1.0) }
}

fn is_wall(segments: &[Segment], l: &Loop, edge: usize) -> bool {
    l.seg
        .get(edge)
        .and_then(|&s| segments.get(s))
        .is_some_and(|s| s.kind == "wall")
}

fn runs(segments: &[Segment], l: &Loop, total: f64) -> Result<Vec<Run>> {
    let n = l.v.len();
    let wall: Vec<bool> = (0..n).map(|e| is_wall(segments, l, e)).collect();
    if wall.iter().all(|&w| !w) {
        return Ok(Vec::new());
    }
    let at = |i: usize| l.v.get(i % n).copied().unwrap_or_default();
    let mut out = Vec::new();
    if wall.iter().all(|&w| w) {
        let mut offset = Vec::new();
        for i in 0..n {
            let n1 = inward(l, at(i + n - 1), at(i));
            let n2 = inward(l, at(i), at(i + 1));
            offset.push(mitre(at(i), n1, n2, total)?);
        }
        out.push(Run {
            vertices: (0..n).collect(),
            offset,
            cyclic: true,
        });
        return Ok(out);
    }
    // Start at a wall edge whose predecessor is not a wall.
    let Some(start) =
        (0..n).find(|&e| wall.get(e) == Some(&true) && wall.get((e + n - 1) % n) == Some(&false))
    else {
        return Ok(out);
    };
    let mut e = start;
    let mut seen = 0;
    while seen < n {
        if wall.get(e % n) != Some(&true) {
            e += 1;
            seen += 1;
            continue;
        }
        let first = e;
        let mut last = e;
        while wall.get((last + 1) % n) == Some(&true) && last + 1 - first < n {
            last += 1;
        }
        // Vertices first ..= last + 1 (the run's edges are first ..= last).
        let vertices: Vec<usize> = (first..=last + 1).map(|i| i % n).collect();
        let mut offset = Vec::new();
        for (k, &vi) in vertices.iter().enumerate() {
            let prev = at(vi + n - 1);
            let next = at(vi + 1);
            let me = at(vi);
            if k == 0 {
                let nw = inward(l, me, next);
                offset.push(end_point(me, prev, nw, total, "starts")?);
            } else if k + 1 == vertices.len() {
                let nw = inward(l, prev, me);
                offset.push(end_point(me, next, nw, total, "ends")?);
            } else {
                let n1 = inward(l, prev, me);
                let n2 = inward(l, me, next);
                offset.push(mitre(me, n1, n2, total)?);
            }
        }
        out.push(Run {
            vertices,
            offset,
            cyclic: false,
        });
        let used = last + 1 - first;
        e = last + 1;
        seen += used;
    }
    Ok(out)
}

fn mitre(v: P, n1: P, n2: P, total: f64) -> Result<P> {
    let c = 1.0 + dot(n1, n2);
    if c < 0.35 {
        return Err(invalid(
            "a wall turns too sharply for the layers: make them thinner or round the corner",
        ));
    }
    Ok(add(v, mul(add(n1, n2), total / c)))
}

/// Where the offset of a wall edge meets the edge that leaves the wall at `v`, toward `other`.
fn end_point(v: P, other: P, n: P, total: f64, which: &str) -> Result<P> {
    let d = unit(sub(other, v));
    let c = dot(d, n);
    let reach = len(sub(other, v));
    // The neighbour must run into the region and be longer than the layers are thick.
    if c < 0.2 {
        return Err(invalid(format!(
            "a wall {which} at an edge that does not run into the region, so the layers cannot end there"
        )));
    }
    let s = total / c;
    if s > 0.9 * reach {
        return Err(invalid(format!(
            "the layers are {total} thick but the edge where a wall {which} is only {reach} long: make them thinner"
        )));
    }
    Ok(add(v, mul(d, s)))
}

fn point_on(a: P, b: P, p: P) -> (f64, f64) {
    let d = sub(b, a);
    let l2 = dot(d, d);
    let u = if l2 > 0.0 {
        (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (u, len(sub(p, add(a, mul(d, u)))))
}

/// A region meshed with layers: the triangles and which edges are boundary.
pub(super) struct Layered {
    pub flat: Flat,
    pub patches: Vec<String>,
    pub kinds: Vec<String>,
}

fn patch_index(names: &mut Vec<String>, kinds: &mut Vec<String>, name: &str, kind: &str) -> usize {
    match names.iter().position(|n| n == name) {
        Some(i) => i,
        None => {
            names.push(name.to_owned());
            kinds.push(kind.to_owned());
            names.len() - 1
        }
    }
}

/// Meshes `region` with `layers` on its walls.
pub(super) fn mesh(region: &Region, options: &Options, layers: &Layers) -> Result<Layered> {
    layers.validate()?;
    let rows = layers.rows();
    let total = rows.last().copied().unwrap_or(0.0);
    let fractions: Vec<f64> = rows.iter().map(|r| r / total).collect();

    // The region the interior is meshed in: every wall run replaced by its offset.
    let mut inner = Region::default();
    let mut all_runs: Vec<(usize, Run, Loop)> = Vec::new();
    for (k, segments) in region.loops.iter().enumerate() {
        let l = to_loop(segments, k == 0);
        let found = runs(segments, &l, total)?;
        if found.is_empty() {
            inner.loops.push(segments.clone());
            continue;
        }
        inner
            .loops
            .push(rebuild(segments, &l, &found, all_runs.len())?);
        for r in found {
            all_runs.push((k, r, to_loop(segments, k == 0)));
        }
    }
    if all_runs.is_empty() {
        return Err(invalid("the region has no wall to put layers on"));
    }

    let tri = triangulate(&inner, options)?;
    let mut pts: Vec<P> = tri.points.clone();
    let mut corners: Vec<Vec<usize>> = tri.triangles.iter().map(|t| t.to_vec()).collect();
    let mut patches: Vec<String> = Vec::new();
    let mut kinds: Vec<String> = Vec::new();
    let mut segs: HashMap<(usize, usize), usize> = HashMap::new();
    let key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };

    // The original patch names first, so the layers' own can be found by name.
    for segments in &region.loops {
        for s in segments {
            patch_index(&mut patches, &mut kinds, &s.patch, &s.kind);
        }
    }
    let layer_of = |name: &str| -> Option<usize> {
        name.strip_prefix("__layer")
            .and_then(|n| n.parse::<usize>().ok())
    };
    for &(a, b, p) in &tri.edges {
        let name = tri.patches.get(p).map_or("", String::as_str);
        if layer_of(name).is_some() {
            continue;
        }
        let i = patch_index(&mut patches, &mut kinds, name, "patch");
        segs.insert(key(a, b), i);
    }

    // The column of points above each wall point, for each point of the offset.
    let mut column: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut make_column =
        |pts: &mut Vec<P>, id: usize, run: &Run, loop_vertices: &[P]| -> Vec<usize> {
            if let Some(c) = column.get(&id) {
                return c.clone();
            }
            let p = pts.get(id).copied().unwrap_or_default();
            // The offset edge the point is on, and how far along it.
            let mut best = (0usize, 0.0f64, f64::MAX);
            let edges = run.offset.len() - usize::from(!run.cyclic);
            for e in 0..edges {
                let a = run.offset.get(e).copied().unwrap_or_default();
                let b = run
                    .offset
                    .get((e + 1) % run.offset.len())
                    .copied()
                    .unwrap_or_default();
                let (u, d) = point_on(a, b, p);
                if d < best.2 {
                    best = (e, u, d);
                }
            }
            let (e, u, _) = best;
            let n = run.vertices.len();
            let va = loop_vertices
                .get(run.vertices.get(e).copied().unwrap_or(0))
                .copied()
                .unwrap_or_default();
            let vb = loop_vertices
                .get(run.vertices.get((e + 1) % n).copied().unwrap_or(0))
                .copied()
                .unwrap_or_default();
            let wall = add(va, mul(sub(vb, va), u));
            let mut col = Vec::new();
            for (r, f) in fractions.iter().enumerate() {
                if r + 1 == fractions.len() {
                    col.push(id);
                } else {
                    pts.push(add(wall, mul(sub(p, wall), *f)));
                    col.push(pts.len() - 1);
                }
            }
            column.insert(id, col.clone());
            col
        };

    for &(a, b, p) in &tri.edges {
        let name = tri.patches.get(p).map_or("", String::as_str);
        let Some(r) = layer_of(name) else { continue };
        let Some((k, run, lp)) = all_runs.get(r) else {
            continue;
        };
        let ca = make_column(&mut pts, a, run, &lp.v);
        let cb = make_column(&mut pts, b, run, &lp.v);
        // The edge a -> b has the interior on its left, so the layer is on its right.
        for l in 0..ca.len().saturating_sub(1) {
            let (Some(&al), Some(&bl), Some(&at), Some(&bt)) =
                (ca.get(l), cb.get(l), ca.get(l + 1), cb.get(l + 1))
            else {
                continue;
            };
            corners.push(vec![bt, at, al, bl]);
        }
        // The wall itself belongs to the wall segment the offset edge came from.
        let (Some(&a0), Some(&b0)) = (ca.first(), cb.first()) else {
            continue;
        };
        let pa = pts.get(a).copied().unwrap_or_default();
        let pb = pts.get(b).copied().unwrap_or_default();
        let mid = mul(add(pa, pb), 0.5);
        let mut best = (0usize, f64::MAX);
        let edges = run.offset.len() - usize::from(!run.cyclic);
        for e in 0..edges {
            let oa = run.offset.get(e).copied().unwrap_or_default();
            let ob = run
                .offset
                .get((e + 1) % run.offset.len())
                .copied()
                .unwrap_or_default();
            let (_, d) = point_on(oa, ob, mid);
            if d < best.1 {
                best = (e, d);
            }
        }
        let vi = run.vertices.get(best.0).copied().unwrap_or(0);
        let segment = lp.seg.get(vi).copied().unwrap_or(0);
        if let Some(s) = region
            .loops
            .get(*k)
            .and_then(|segments| segments.get(segment))
        {
            let i = patch_index(&mut patches, &mut kinds, &s.patch, &s.kind);
            segs.insert(key(a0, b0), i);
        }
    }

    // The ends of each run: the layer lines along the edge that leaves the wall.
    for (r, (k, run, lp)) in all_runs.iter().enumerate() {
        if run.cyclic {
            continue;
        }
        let name = format!("__layer{r}");
        let on_run: Vec<usize> = tri
            .edges
            .iter()
            .filter(|e| tri.patches.get(e.2).map(String::as_str) == Some(name.as_str()))
            .flat_map(|e| [e.0, e.1])
            .collect();
        for (end, which) in [(0usize, 0usize), (run.offset.len() - 1, 1)] {
            let target = run.offset.get(end).copied().unwrap_or_default();
            let Some(&id) = on_run.iter().min_by(|&&x, &&y| {
                let dx = len(sub(pts.get(x).copied().unwrap_or_default(), target));
                let dy = len(sub(pts.get(y).copied().unwrap_or_default(), target));
                dx.total_cmp(&dy)
            }) else {
                continue;
            };
            let col = make_column(&mut pts, id, run, &lp.v);
            // The neighbour edge: before the first vertex of the run, or after the last.
            let n = lp.v.len();
            let vi = run
                .vertices
                .get(if which == 0 {
                    0
                } else {
                    run.vertices.len() - 1
                })
                .copied()
                .unwrap_or(0);
            let edge = if which == 0 { (vi + n - 1) % n } else { vi % n };
            let segment = lp.seg.get(edge).copied().unwrap_or(0);
            let Some(s) = region
                .loops
                .get(*k)
                .and_then(|segments| segments.get(segment))
            else {
                continue;
            };
            let i = patch_index(&mut patches, &mut kinds, &s.patch, &s.kind);
            for pair in col.windows(2) {
                if let (Some(&x), Some(&y)) = (pair.first(), pair.get(1)) {
                    segs.insert(key(x, y), i);
                }
            }
        }
    }

    Ok(Layered {
        flat: Flat::from_parts(pts, &corners, segs),
        patches,
        kinds,
    })
}

/// The loop with every wall run replaced by the segments of its offset, named for the run.
fn rebuild(
    segments: &[Segment],
    l: &Loop,
    found: &[Run],
    first_run: usize,
) -> Result<Vec<Segment>> {
    // The offset replaces each run's polyline; a neighbour's end moves to where the offset meets it.
    let n = l.v.len();
    let mut v: Vec<P> = l.v.clone();
    let mut tag: Vec<Option<usize>> = vec![None; n];
    for (r, run) in found.iter().enumerate() {
        for (k, &vi) in run.vertices.iter().enumerate() {
            if let (Some(slot), Some(&o)) = (v.get_mut(vi), run.offset.get(k)) {
                *slot = o;
            }
        }
        let edges = run.vertices.len() - usize::from(!run.cyclic);
        for k in 0..edges {
            if let Some(&vi) = run.vertices.get(k)
                && let Some(t) = tag.get_mut(vi)
            {
                *t = Some(first_run + r);
            }
        }
    }
    let mut out: Vec<Segment> = Vec::new();
    for e in 0..n {
        let a = v.get(e).copied().unwrap_or_default();
        let b = v.get((e + 1) % n).copied().unwrap_or_default();
        let source = l.seg.get(e).copied().unwrap_or(0);
        let Some(origin) = segments.get(source) else {
            continue;
        };
        let (patch, kind) = match tag.get(e).copied().flatten() {
            Some(run) => (format!("__layer{run}"), "patch".to_owned()),
            None => (origin.patch.clone(), origin.kind.clone()),
        };
        match out.last_mut() {
            Some(last) if last.patch == patch => last.points.push(b),
            _ => out.push(Segment {
                points: vec![a, b],
                patch,
                kind,
                size: origin.size,
            }),
        }
    }
    // A loop is closed: its last segment may continue the first.
    if out.len() > 1
        && let (Some(first), Some(last)) = (out.first().map(|s| s.patch.clone()), out.last())
        && first == last.patch
    {
        let tail = out.pop();
        if let (Some(tail), Some(head)) = (tail, out.first_mut()) {
            let mut points = tail.points;
            points.extend(head.points.iter().skip(1));
            head.points = points;
        }
    }
    Ok(out)
}
