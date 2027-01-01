//! The mesh topology: points, faces, and the cells on each side of a face.
//!
//! The layout is the face-addressed one OpenFOAM uses, so a case on disk maps
//! onto it without conversion:
//!
//! - every face has an *owner* cell, and the internal ones a *neighbour*;
//! - internal faces come first, then each boundary patch's faces in a block;
//! - a face's points are ordered so that its normal points out of its owner.

use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::{FaceList, RawPolyMesh};

use crate::error::{MeshError, Result};

/// What a boundary patch is, which decides how the solver treats it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchKind {
    Patch,
    Wall,
    /// The unused direction of a 2D case.
    Empty,
    /// The two sides of an axisymmetric wedge.
    Wedge,
    SymmetryPlane,
    Symmetry,
    Cyclic,
    /// One side of the seam between a part that moves and the rest, `cyclicAMI`.
    Sliding,
    Processor,
    /// A type this engine does not know yet, kept by name.
    Other(String),
}

impl PatchKind {
    pub fn from_name(name: &str) -> Self {
        match name {
            "patch" => Self::Patch,
            "wall" => Self::Wall,
            "empty" => Self::Empty,
            "wedge" => Self::Wedge,
            "symmetryPlane" => Self::SymmetryPlane,
            "symmetry" => Self::Symmetry,
            "cyclic" => Self::Cyclic,
            "cyclicAMI" => Self::Sliding,
            "processor" => Self::Processor,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Patch => "patch",
            Self::Wall => "wall",
            Self::Empty => "empty",
            Self::Wedge => "wedge",
            Self::SymmetryPlane => "symmetryPlane",
            Self::Symmetry => "symmetry",
            Self::Cyclic => "cyclic",
            Self::Sliding => "cyclicAMI",
            Self::Processor => "processor",
            Self::Other(name) => name,
        }
    }

    /// Patches that only reduce the dimension of the case, and carry no flow
    /// through them in any direction that matters.
    pub fn is_constraint_of_dimension(&self) -> bool {
        matches!(self, Self::Empty | Self::Wedge)
    }

    /// One of two patches whose faces [`PolyMesh::join_periodic`] makes faces between cells.
    pub fn is_joined(&self) -> bool {
        matches!(self, Self::Cyclic | Self::Sliding)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub name: String,
    pub kind: PatchKind,
    pub start: usize,
    pub size: usize,
    pub groups: Vec<String>,
    /// The patch a period away from this one, for a cyclic one, or the other side of the seam.
    pub neighbour_patch: Option<String>,
    /// The axis it turns about to become that one, when it does.
    pub axis: Option<crate::periodic::Axis>,
}

impl Patch {
    pub fn faces(&self) -> std::ops::Range<usize> {
        self.start..self.start + self.size
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PolyMesh {
    pub(crate) points: Vec<Vec3>,
    pub(crate) faces: FaceList,
    pub(crate) owner: Vec<usize>,
    pub(crate) neighbour: Vec<usize>,
    pub(crate) patches: Vec<Patch>,
    pub(crate) n_cells: usize,
    pub(crate) addressing: crate::addressing::Lazy,
    /// What the mesh was before its periodic sides were made one.
    pub(crate) periodic: Option<std::sync::Arc<crate::periodic::Periodic>>,
}

impl PolyMesh {
    /// Reads `<case>/constant/polyMesh` and checks it is a usable mesh.
    pub fn read_case(case: impl AsRef<Path>) -> Result<Self> {
        Self::from_raw(RawPolyMesh::read_case(case)?)
    }

    /// The mesh of the case as it was at `time`, if it moves.
    pub fn read_case_at(case: impl AsRef<Path>, time: &str) -> Result<Self> {
        Self::from_raw(RawPolyMesh::read_case_at(case, time)?)
    }

    /// Builds a mesh from its parts, refusing any that do not fit together.
    ///
    /// What is refused is what would make later code index out of range or
    /// divide a cell between two meshes. Poor quality (skewed, non-orthogonal
    /// cells) is accepted here and reported by [`crate::check`].
    pub fn from_raw(raw: RawPolyMesh) -> Result<Self> {
        let RawPolyMesh {
            points,
            faces,
            owner,
            neighbour,
            patches,
            cell_zones: _,
            face_zones: _,
        } = raw;
        let invalid = |m: String| Err(MeshError::Invalid(m));

        let n_faces = faces.len();
        if n_faces == 0 {
            return invalid("the mesh has no faces".into());
        }
        if owner.len() != n_faces {
            return invalid(format!("{} faces but {} owners", n_faces, owner.len()));
        }
        if neighbour.len() > n_faces {
            return invalid(format!(
                "{} neighbours for {} faces",
                neighbour.len(),
                n_faces
            ));
        }
        for i in 0..n_faces {
            let f = faces.face(i);
            if f.len() < 3 {
                return invalid(format!("face {i} has {} points", f.len()));
            }
            if let Some(&p) = f.iter().find(|&&p| p >= points.len()) {
                return invalid(format!("face {i} uses point {p}, of {}", points.len()));
            }
        }
        if let Some(p) = points
            .iter()
            .position(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
        {
            return invalid(format!("point {p} is not a finite position"));
        }

        // A closed cell has at least four faces and a face has at most two
        // cells, so a label as large as the face count cannot be real; the
        // check also bounds every per-cell allocation by the input's size.
        let n_cells = match owner.iter().chain(&neighbour).max() {
            None => 0,
            Some(&m) if m < n_faces => m + 1,
            Some(&m) => return invalid(format!("cell {m} in a mesh of {n_faces} faces")),
        };
        let mut seen = vec![false; n_cells];
        for &c in owner.iter().chain(&neighbour) {
            if let Some(s) = seen.get_mut(c) {
                *s = true;
            }
        }
        if let Some(c) = seen.iter().position(|&s| !s) {
            return invalid(format!("cell {c} has no faces"));
        }
        for (i, (&o, &n)) in owner.iter().zip(&neighbour).enumerate() {
            if o == n {
                return invalid(format!("internal face {i} has cell {o} on both sides"));
            }
        }

        let n_internal = neighbour.len();
        let mut next = n_internal;
        let mut out = Vec::with_capacity(patches.len());
        for p in patches {
            if p.start_face != next {
                return invalid(format!(
                    "patch '{}' starts at face {}, expected {next}",
                    p.name, p.start_face
                ));
            }
            next = p
                .start_face
                .checked_add(p.n_faces)
                .filter(|&end| end <= n_faces)
                .ok_or_else(|| {
                    MeshError::Invalid(format!("patch '{}' runs past the last face", p.name))
                })?;
            if out.iter().any(|q: &Patch| q.name == p.name) {
                return invalid(format!("two patches are named '{}'", p.name));
            }
            let axis = match PatchKind::from_name(&p.kind) {
                PatchKind::Cyclic => crate::periodic::Axis::read(&p.name, &p.dict)?,
                _ => None,
            };
            out.push(Patch {
                axis,
                kind: PatchKind::from_name(&p.kind),
                name: p.name,
                start: p.start_face,
                size: p.n_faces,
                groups: p.groups,
                neighbour_patch: p.dict.word("neighbourPatch").map(str::to_owned),
            });
        }
        if next != n_faces {
            return invalid(format!("faces {next}..{n_faces} belong to no patch"));
        }

        Ok(Self {
            points,
            faces,
            owner,
            neighbour,
            patches: out,
            n_cells,
            addressing: Default::default(),
            periodic: None,
        })
    }

    pub fn points(&self) -> &[Vec3] {
        &self.points
    }

    pub fn n_points(&self) -> usize {
        self.points.len()
    }

    pub fn n_faces(&self) -> usize {
        self.faces.len()
    }

    pub fn n_internal_faces(&self) -> usize {
        self.neighbour.len()
    }

    pub fn n_cells(&self) -> usize {
        self.n_cells
    }

    pub fn faces(&self) -> &FaceList {
        &self.faces
    }

    /// The points of face `i`; empty for an index out of range.
    pub fn face(&self, i: usize) -> &[usize] {
        self.faces.face(i)
    }

    pub fn owner(&self) -> &[usize] {
        &self.owner
    }

    pub fn neighbour(&self) -> &[usize] {
        &self.neighbour
    }

    /// The two cells of every internal face and the cells cut into ranges for threads.
    pub fn addressing(&self) -> &std::sync::Arc<crate::Addressing> {
        self.addressing.of(self)
    }

    pub fn patches(&self) -> &[Patch] {
        &self.patches
    }

    pub fn patch(&self, name: &str) -> Option<&Patch> {
        self.patches.iter().find(|p| p.name == name)
    }

    /// The point positions of face `i`, in order.
    pub fn face_points(&self, i: usize) -> impl Iterator<Item = Vec3> + '_ {
        self.face(i)
            .iter()
            .filter_map(|&p| self.points.get(p).copied())
    }
}
