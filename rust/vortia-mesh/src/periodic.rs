// SPDX-License-Identifier: MIT OR Apache-2.0
//! Periodic sides: two patches of a mesh that are the same place one period apart, as the inlet
//! and the outlet of one pitch of a bank of tubes.
//!
//! What leaves through one comes in through the other, so for the equations a face of the pair is
//! a face between two cells like any other. [`PolyMesh::join_periodic`] makes it one: the two
//! faces become a single internal face, whose neighbour stands a period away from where the mesh
//! has it. Everything that works face by face is then implicit across the period and needs no
//! condition of its own; only what measures from the neighbour's centre has to put it where the
//! owner sees it ([`PolyMesh::across`]). The patches stay, with no faces, and the cells keep their
//! numbers. The files of a case keep the mesh as it was: [`PolyMesh::to_file_faces`] and
//! [`PolyMesh::from_file_faces`] carry a field on the faces between the two.
//!
//! The pair is a translation, or, when both patches say `transform rotational` with a
//! `rotationAxis` and a `rotationCentre`, a turn about that axis, as the two sides of one passage
//! of a wheel: then the neighbour's vectors turn too. The turn must go a whole number of times
//! into the circle. The two sides must have the same faces, in any order.

use std::sync::Arc;

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FaceList};

use crate::error::{MeshError, Result};
use crate::geometry::MeshGeometry;
use crate::polymesh::{Patch, PatchKind, PolyMesh};

/// How far, over the size of a face, the two faces of a pair may be from a period apart.
const TOLERANCE: f64 = 1.0e-3;

/// Two patches that are the same place, and how far the second is from the first.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    /// The two patches, by their place in the mesh's list.
    pub patches: [usize; 2],
    /// From the first patch to the second.
    pub shift: Vec3,
    /// How many times the pair goes into the circle, for one that turns.
    pub turns: Option<usize>,
}

/// The axis a pair of patches turns about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// Of length one.
    pub along: Vec3,
    pub centre: Vec3,
}

impl Axis {
    /// The one the entry of a patch gives, if it says `transform rotational`.
    pub(crate) fn read(patch: &str, dict: &Dictionary) -> Result<Option<Self>> {
        let invalid = |what: String| {
            Err(MeshError::Invalid(format!(
                "the periodic patch '{patch}' {what}"
            )))
        };
        match dict.word("transform") {
            None | Some("unknown" | "translational" | "noOrdering" | "none") => return Ok(None),
            Some("rotational") => {}
            Some(other) => {
                return invalid(format!("has the transform '{other}', which is not known"));
            }
        }
        let vector = |key: &str| {
            let [x, y, z] = dict.value(key)?.as_list()? else {
                return None;
            };
            let v = Vec3::new(x.as_scalar()?, y.as_scalar()?, z.as_scalar()?);
            v.norm().is_finite().then_some(v)
        };
        let along = vector("rotationAxis").filter(|v| v.norm() > 0.0);
        let (Some(along), Some(centre)) = (along, vector("rotationCentre")) else {
            return invalid(
                "turns, but does not say about what: it needs a rotationAxis and a rotationCentre"
                    .into(),
            );
        };
        Ok(Some(Self {
            along: along / along.norm(),
            centre,
        }))
    }

    /// The turn by `angle` radians.
    fn turn(&self, angle: f64) -> [[f64; 3]; 3] {
        let (n, (s, c)) = (self.along, angle.sin_cos());
        let t = 1.0 - c;
        [
            [
                c + t * n.x * n.x,
                t * n.x * n.y - s * n.z,
                t * n.x * n.z + s * n.y,
            ],
            [
                t * n.y * n.x + s * n.z,
                c + t * n.y * n.y,
                t * n.y * n.z - s * n.x,
            ],
            [
                t * n.z * n.x - s * n.y,
                t * n.z * n.y + s * n.x,
                c + t * n.z * n.z,
            ],
        ]
    }
}

/// What takes the neighbour of a joined face to where its owner sees it: a turn, if the pair
/// turns, and then a shift.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Across {
    pub turn: Option<[[f64; 3]; 3]>,
    pub shift: Vec3,
}

fn times(t: &[[f64; 3]; 3], v: Vec3) -> Vec3 {
    let [a, b, c] = t.map(|[x, y, z]| Vec3::new(x, y, z).dot(v));
    Vec3::new(a, b, c)
}

fn times_transposed(t: &[[f64; 3]; 3], v: Vec3) -> Vec3 {
    let [a, b, c] = t.map(|[x, y, z]| Vec3::new(x, y, z));
    a * v.x + b * v.y + c * v.z
}

impl Across {
    /// A point of the neighbour's side, where the owner sees it.
    pub fn seen(&self, at: Vec3) -> Vec3 {
        self.turn.map_or(at, |t| times(&t, at)) + self.shift
    }

    /// A point of the owner's side, where the neighbour sees it.
    pub fn back(&self, at: Vec3) -> Vec3 {
        let at = at - self.shift;
        self.turn.map_or(at, |t| times_transposed(&t, at))
    }
}

/// What a joined mesh keeps of the one it was made from.
#[derive(Debug, PartialEq)]
pub struct Periodic {
    /// The mesh as its files have it.
    original: PolyMesh,
    geometry: MeshGeometry,
    pairs: Vec<Pair>,
    /// The face of the original each face is, or the one on its owner's side.
    face: Vec<usize>,
    /// For each internal face that was a pair, ascending: the face, the original face on its
    /// neighbour's side, and what takes the neighbour to where the owner sees it.
    joined: Vec<(usize, usize, Across)>,
}

impl PolyMesh {
    /// The same mesh with the two faces of every periodic pair made one. A mesh with no periodic
    /// patches comes back as it is.
    pub fn join_periodic(self) -> Result<Self> {
        if self.periodic.is_some() || self.patches().iter().all(|p| p.kind != PatchKind::Cyclic) {
            return Ok(self);
        }
        let geometry = MeshGeometry::compute(&self);
        let pairs = pairs(&self, &geometry)?;

        // Every internal face to be: its two cells, the original face, and its twin.
        struct Face {
            cells: (usize, usize),
            face: usize,
            twin: Option<(usize, Across)>,
        }
        let cell = |f: usize| self.owner().get(f).copied().unwrap_or(0);
        let centre = |f: usize| geometry.face_centres.get(f).copied().unwrap_or_default();
        let mut inner: Vec<Face> = self
            .owner()
            .iter()
            .zip(self.neighbour())
            .enumerate()
            .map(|(face, (&o, &n))| Face {
                cells: (o, n),
                face,
                twin: None,
            })
            .collect();
        for (pair, turn, twins) in &pairs {
            for &(a, b) in twins {
                if cell(a) == cell(b) {
                    return Err(MeshError::Invalid(format!(
                        "cell {} is on both sides of the periodic pair {}: it needs two cells or more from one side to the other",
                        cell(a),
                        names(&self, pair)
                    )));
                }
                let first = cell(a) < cell(b);
                let (a, b) = if first { (a, b) } else { (b, a) };
                // `turn` takes the first side to the second, and this one the other way.
                let turn = turn.map(|t| if first { transposed(&t) } else { t });
                let there = turn.map_or(centre(b), |t| times(&t, centre(b)));
                inner.push(Face {
                    cells: (cell(a), cell(b)),
                    face: a,
                    twin: Some((
                        b,
                        Across {
                            turn,
                            shift: centre(a) - there,
                        },
                    )),
                });
            }
        }
        // The order the smoothers and the threads rely on.
        inner.sort_by_key(|f| (f.cells, f.twin.is_some()));

        let mut faces = FaceList::default();
        let mut owner = Vec::with_capacity(self.n_faces());
        let mut neighbour = Vec::with_capacity(inner.len());
        let mut face = Vec::with_capacity(self.n_faces());
        let mut joined = Vec::new();
        for (i, f) in inner.iter().enumerate() {
            faces.push(self.face(f.face));
            owner.push(f.cells.0);
            neighbour.push(f.cells.1);
            face.push(f.face);
            if let Some((twin, across)) = f.twin {
                joined.push((i, twin, across));
            }
        }
        let mut patches = Vec::with_capacity(self.patches().len());
        for p in self.patches() {
            let start = owner.len();
            let size = if p.kind == PatchKind::Cyclic {
                0
            } else {
                for f in p.faces() {
                    faces.push(self.face(f));
                    owner.push(cell(f));
                    face.push(f);
                }
                p.size
            };
            patches.push(Patch {
                start,
                size,
                ..p.clone()
            });
        }
        Ok(Self {
            points: self.points().to_vec(),
            faces,
            owner,
            neighbour,
            patches,
            n_cells: self.n_cells(),
            addressing: Default::default(),
            periodic: Some(Arc::new(Periodic {
                pairs: pairs.into_iter().map(|(p, ..)| p).collect(),
                original: self,
                geometry,
                face,
                joined,
            })),
        })
    }

    /// The periodic pairs that were made one; none unless the mesh came from
    /// [`join_periodic`](Self::join_periodic).
    pub fn periodic_pairs(&self) -> &[Pair] {
        self.periodic.as_ref().map_or(&[], |p| &p.pairs)
    }

    /// How many times the mesh goes into the circle, when its periodic sides turn into each other:
    /// one passage of a wheel stands for that many. 1 for any other mesh.
    pub fn passages(&self, geometry: &MeshGeometry) -> Result<usize> {
        if self.patches().iter().all(|p| p.axis.is_none()) {
            return Ok(1);
        }
        let turns = pairs(self, geometry)?.into_iter().filter_map(|p| p.0.turns);
        Ok(turns.max().unwrap_or(1))
    }

    /// The internal faces that were a periodic pair, ascending, each with what takes its
    /// neighbour to where its owner sees it.
    pub fn joined_faces(&self) -> impl Iterator<Item = (usize, Across)> + '_ {
        let joined = self.periodic.as_ref().map_or(&[][..], |p| &p.joined);
        joined.iter().map(|&(f, _, across)| (f, across))
    }

    /// What takes the neighbour of face `f` to where the owner sees it; none but across a period.
    pub fn across(&self, f: usize) -> Option<&Across> {
        let p = self.periodic.as_ref()?;
        let i = p.joined.binary_search_by_key(&f, |j| j.0).ok()?;
        p.joined.get(i).map(|j| &j.2)
    }

    /// The mesh the case's files describe: this one, or the one it was joined from.
    pub fn file_mesh(&self) -> &PolyMesh {
        self.periodic.as_ref().map_or(self, |p| &p.original)
    }

    /// The geometry of a joined mesh, from the one it was made from.
    pub(crate) fn joined_geometry(&self) -> Option<MeshGeometry> {
        let p = self.periodic.as_ref()?;
        let of = |v: &[Vec3]| {
            let at = |f: &usize| v.get(*f).copied().unwrap_or_default();
            p.face.iter().map(at).collect()
        };
        Some(MeshGeometry {
            face_centres: of(&p.geometry.face_centres),
            face_areas: of(&p.geometry.face_areas),
            cell_centres: p.geometry.cell_centres.clone(),
            cell_volumes: p.geometry.cell_volumes.clone(),
        })
    }

    /// The geometry of the mesh the case's files describe, when it is not this one's.
    pub fn file_geometry(&self) -> Option<&MeshGeometry> {
        self.periodic.as_ref().map(|p| &p.geometry)
    }

    /// A flux on the faces of this mesh, on those of [`file_mesh`](Self::file_mesh): what a face
    /// of a pair lets out on one side comes in on the other.
    pub fn to_file_faces(&self, flux: &[f64]) -> Vec<f64> {
        let Some(p) = &self.periodic else {
            return flux.to_vec();
        };
        let mut out = vec![0.0; p.original.n_faces()];
        let mut set = |f: usize, v: f64| {
            if let Some(slot) = out.get_mut(f) {
                *slot = v;
            }
        };
        for (&f, &v) in p.face.iter().zip(flux) {
            set(f, v);
        }
        for &(f, twin, _) in &p.joined {
            set(twin, -flux.get(f).copied().unwrap_or(0.0));
        }
        out
    }

    /// The other way round: a flux read from the case's files, on the faces of this mesh.
    pub fn from_file_faces(&self, flux: Vec<f64>) -> Vec<f64> {
        let Some(p) = &self.periodic else {
            return flux;
        };
        let at = |f: &usize| flux.get(*f).copied().unwrap_or(0.0);
        p.face.iter().map(at).collect()
    }
}

fn names(mesh: &PolyMesh, pair: &Pair) -> String {
    let name = |i: usize| mesh.patches().get(i).map_or("?", |p| p.name.as_str());
    let [a, b] = pair.patches;
    format!("'{}' and '{}'", name(a), name(b))
}

fn transposed(t: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = *t;
    [[xx, yx, zx], [xy, yy, zy], [xz, yz, zz]]
}

/// The faces of a pair, two by two.
type Twins = Vec<(usize, usize)>;

/// A pair, the turn that takes its first side to its second, and which face goes with which.
type Matched = (Pair, Option<[[f64; 3]; 3]>, Twins);

/// Every periodic pair of the mesh, and which face goes with which.
fn pairs(mesh: &PolyMesh, geo: &MeshGeometry) -> Result<Vec<Matched>> {
    let invalid = |m: String| Err(MeshError::Invalid(m));
    let mut out = Vec::new();
    for (i, a) in mesh.patches().iter().enumerate() {
        if a.kind != PatchKind::Cyclic {
            continue;
        }
        let Some(other) = &a.neighbour_patch else {
            return invalid(format!(
                "patch '{}' is cyclic but does not name its neighbourPatch",
                a.name
            ));
        };
        let mut found = mesh.patches().iter().enumerate();
        let Some((j, b)) =
            found.find(|(j, b)| *j != i && b.name == *other && b.kind == PatchKind::Cyclic)
        else {
            return invalid(format!(
                "patch '{}' names '{other}' as its other side, which is not a cyclic patch of the mesh",
                a.name
            ));
        };
        if b.neighbour_patch.as_deref() != Some(a.name.as_str()) {
            return invalid(format!(
                "patch '{}' names '{other}' as its other side, but '{other}' names another",
                a.name
            ));
        }
        if i > j {
            continue;
        }
        if a.axis != b.axis {
            return invalid(format!(
                "the periodic sides '{}' and '{}' must turn about the same axis, or neither turn",
                a.name, b.name
            ));
        }
        if a.size != b.size || a.size == 0 {
            return invalid(format!(
                "the periodic sides '{}' and '{}' have {} and {} faces: they must have the same ones",
                a.name, b.name, a.size, b.size
            ));
        }
        out.push(matched(geo, (i, a), (j, b))?);
    }
    Ok(out)
}

/// The faces of two sides, matched by where they are.
fn matched(
    geo: &MeshGeometry,
    (i, a): (usize, &Patch),
    (j, b): (usize, &Patch),
) -> Result<Matched> {
    let area = |f: usize| geo.face_areas.get(f).copied().unwrap_or_default();
    let centre = |f: usize| geo.face_centres.get(f).copied().unwrap_or_default();
    let middle = |p: &Patch| {
        let (sum, weight) = p.faces().fold((Vec3::default(), 0.0), |(s, w), f| {
            let m = area(f).norm();
            (s + centre(f) * m, w + m)
        });
        sum / weight.max(f64::MIN_POSITIVE)
    };
    let mut shift = middle(b) - middle(a);
    let (turn, turns) = match a.axis {
        None => (None, None),
        Some(axis) => {
            let (turn, turns) = turning(axis, (a, middle(a)), (b, middle(b)))?;
            shift = axis.centre - times(&turn, axis.centre);
            (Some(turn), Some(turns))
        }
    };
    // Where a point of the first side is on the second.
    let there = |v: Vec3| turn.map_or(v, |t| times(&t, v)) + shift;
    // Along the period the two sides are the same, so faces are told apart by where they are
    // across it: sorted by a direction that is not special to any mesh, the two of a pair are
    // close in the list.
    let along = Vec3::new(0.734_521, 0.481_393, 0.478_637);
    let sorted = |p: &Patch, at: &dyn Fn(usize) -> Vec3| {
        let mut v: Vec<(f64, usize)> = p.faces().map(|f| (at(f).dot(along), f)).collect();
        v.sort_by(|x, y| x.0.total_cmp(&y.0));
        v
    };
    let first = sorted(a, &|f| there(centre(f)));
    let second = sorted(b, &centre);
    let mut taken = vec![false; second.len()];
    let mut twins = Vec::with_capacity(a.size);
    let mut from = 0;
    for &(key, f) in &first {
        let reach = TOLERANCE * area(f).norm().sqrt();
        while second.get(from).is_some_and(|s| s.0 < key - reach) {
            from += 1;
        }
        let near = second
            .iter()
            .enumerate()
            .skip(from)
            .take_while(|(_, s)| s.0 <= key + reach);
        let twin = near
            .filter(|(k, _)| !taken.get(*k).copied().unwrap_or(true))
            .map(|(k, s)| (k, s.1, (centre(s.1) - there(centre(f))).norm()))
            .filter(|&(_, g, gap)| {
                let turned = turn.map_or(area(f), |t| times(&t, area(f)));
                gap <= reach && (turned + area(g)).norm() <= TOLERANCE.sqrt() * area(f).norm()
            })
            .min_by(|x, y| x.2.total_cmp(&y.2));
        let Some((k, g, _)) = twin else {
            let at = centre(f);
            let away = match turns {
                Some(n) => format!("1/{n} of a turn"),
                None => format!("{:.6}", shift.norm()),
            };
            return Err(MeshError::Invalid(format!(
                "the periodic sides '{}' and '{}' do not match: the face at ({:.6} {:.6} {:.6}) has none a period of {away} away on the other side",
                a.name, b.name, at.x, at.y, at.z
            )));
        };
        if let Some(t) = taken.get_mut(k) {
            *t = true;
        }
        twins.push((f, g));
    }
    let pair = Pair {
        patches: [i, j],
        shift: middle(b) - middle(a),
        turns,
    };
    Ok((pair, turn, twins))
}

/// The turn about `axis` that takes one side to the other, by where their middles are, and how
/// many times it goes into the circle.
fn turning(
    axis: Axis,
    (a, from): (&Patch, Vec3),
    (b, to): (&Patch, Vec3),
) -> Result<([[f64; 3]; 3], usize)> {
    let across = |v: Vec3| {
        let v = v - axis.centre;
        v - axis.along * v.dot(axis.along)
    };
    let (p, q) = (across(from), across(to));
    let angle = axis.along.dot(p.cross(q)).atan2(p.dot(q));
    let turns = std::f64::consts::TAU / angle.abs();
    let whole = turns.round();
    if !(p.norm() > 0.0 && turns.is_finite() && (turns - whole).abs() <= TOLERANCE * whole) {
        return Err(MeshError::Invalid(format!(
            "the periodic sides '{}' and '{}' are {:.3} degrees apart about their axis, which does not go a whole number of times into the circle",
            a.name,
            b.name,
            angle.abs().to_degrees()
        )));
    }
    let exact = (std::f64::consts::TAU / whole).copysign(angle);
    Ok((axis.turn(exact), whole as usize))
}

#[cfg(test)]
mod tests {
    use vortia_core::Aabb;

    use super::*;
    use crate::blocks::structured_box_raw;

    /// A box of `n` cells, 1 by 1 by 1, with x periodic.
    fn periodic_box(n: [usize; 3]) -> vortia_foamfile::RawPolyMesh {
        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let mut raw = structured_box_raw(bounds, n).unwrap();
        for (a, b) in [("xMin", "xMax"), ("xMax", "xMin")] {
            let p = raw.patches.iter_mut().find(|p| p.name == a).unwrap();
            p.kind = "cyclic".into();
            p.dict.set(
                "neighbourPatch",
                vortia_foamfile::Entry::Values(vec![vortia_foamfile::Value::Word(b.into())]),
            );
        }
        raw
    }

    #[test]
    fn two_periodic_sides_become_faces_between_cells() {
        let mesh = PolyMesh::from_raw(periodic_box([4, 3, 2])).unwrap();
        let (faces, inner) = (mesh.n_faces(), mesh.n_internal_faces());
        let joined = mesh.clone().join_periodic().unwrap();
        assert_eq!(joined.n_cells(), 24);
        assert_eq!(joined.n_internal_faces(), inner + 6);
        assert_eq!(joined.n_faces(), faces - 6);
        assert_eq!(joined.patch("xMin").unwrap().size, 0);
        assert_eq!(joined.joined_faces().count(), 6);
        assert_eq!(joined.file_mesh(), &mesh);
        // The threads can still cut it.
        assert!(!joined.addressing().blocks().is_empty());
        // Every cell is closed, and the neighbour across the period is one cell away.
        let geo = MeshGeometry::compute(&joined);
        let mut sum = vec![Vec3::default(); 24];
        for f in 0..joined.n_faces() {
            sum[joined.owner()[f]] = sum[joined.owner()[f]] + geo.face_areas[f];
            if let Some(&n) = joined.neighbour().get(f) {
                sum[n] = sum[n] - geo.face_areas[f];
            }
        }
        assert!(sum.iter().all(|s| s.norm() < 1e-14));
        for (f, across) in joined.joined_faces() {
            let (o, n) = (joined.owner()[f], joined.neighbour()[f]);
            let d = across.seen(geo.cell_centres[n]) - geo.cell_centres[o];
            assert!((d.norm() - 0.25).abs() < 1e-14, "{d:?}");
            assert!(d.dot(geo.face_areas[f]) > 0.0);
            assert_eq!(joined.across(f), Some(&across));
        }
        let plain = (0..joined.n_internal_faces())
            .find(|f| joined.joined_faces().all(|(j, _)| j != *f))
            .unwrap();
        assert_eq!(joined.across(plain), None);
    }

    #[test]
    fn a_flux_goes_to_the_files_and_back() {
        let mesh = PolyMesh::from_raw(periodic_box([3, 2, 2])).unwrap();
        let geo = MeshGeometry::compute(&mesh);
        let joined = mesh.clone().join_periodic().unwrap();
        // A uniform flow along x, skewed upwards.
        let v = Vec3::new(2.0, 0.5, 0.0);
        let through =
            |g: &MeshGeometry| -> Vec<f64> { g.face_areas.iter().map(|s| s.dot(v)).collect() };
        let on_joined = through(&MeshGeometry::compute(&joined));
        let on_file = joined.to_file_faces(&on_joined);
        for (a, b) in on_file.iter().zip(&through(&geo)) {
            assert!((a - b).abs() < 1e-14, "{a} {b}");
        }
        assert_eq!(joined.from_file_faces(on_file), on_joined);
    }

    #[test]
    fn faces_in_another_order_are_matched_by_place() {
        let mut raw = periodic_box([3, 4, 3]);
        let p = raw.patches.iter().find(|p| p.name == "xMax").unwrap();
        let (start, n) = (p.start_face, p.n_faces);
        let mut faces = FaceList::default();
        let mut owner = raw.owner.clone();
        for (f, cell) in owner.iter_mut().enumerate() {
            let from = if (start..start + n).contains(&f) {
                start + n - 1 - (f - start)
            } else {
                f
            };
            faces.push(raw.faces.face(from));
            *cell = raw.owner[from];
        }
        raw.faces = faces;
        raw.owner = owner;
        let joined = PolyMesh::from_raw(raw).unwrap().join_periodic().unwrap();
        let geo = MeshGeometry::compute(&joined);
        for (f, across) in joined.joined_faces() {
            let (o, n) = (joined.owner()[f], joined.neighbour()[f]);
            let d = across.seen(geo.cell_centres[n]) - geo.cell_centres[o];
            assert!((d.norm() - 1.0 / 3.0).abs() < 1e-14, "{d:?}");
        }
    }

    #[test]
    fn sides_that_cannot_be_joined_say_why() {
        let refused = |raw| {
            PolyMesh::from_raw(raw)
                .and_then(PolyMesh::join_periodic)
                .unwrap_err()
                .to_string()
        };
        // One cell from side to side.
        assert!(refused(periodic_box([1, 2, 2])).contains("two cells or more"));
        // No other side named.
        let mut raw = periodic_box([3, 2, 2]);
        raw.patches[0].dict = Default::default();
        assert!(refused(raw).contains("neighbourPatch"));
        // A side whose faces are elsewhere: its points moved along y but for the ends.
        let mut raw = periodic_box([3, 2, 2]);
        for p in &mut raw.points {
            if p.x > 0.99 && (p.y - 0.5).abs() < 0.1 {
                p.y += 0.2;
            }
        }
        assert!(refused(raw).contains("do not match"));
    }

    #[test]
    fn a_mesh_without_periodic_sides_is_left_alone() {
        let mut raw = periodic_box([2, 2, 2]);
        for p in &mut raw.patches {
            p.kind = "patch".into();
        }
        let mesh = PolyMesh::from_raw(raw).unwrap();
        let same = mesh.clone().join_periodic().unwrap();
        assert_eq!(same, mesh);
        assert_eq!(same.to_file_faces(&[1.0, 2.0]), [1.0, 2.0]);
    }
}
