//! An SU2 mesh (`.su2`, the native text format of the SU2 solver) as the files
//! of a `polyMesh`.
//!
//! The file is a list of keyword lines (`NDIME=`, `NELEM=`, `NPOIN=`,
//! `NMARK=`, `MARKER_TAG=`, `MARKER_ELEMS=`) each followed by its records:
//! the elements (VTK numbers: line 3, triangle 5, quadrilateral 9,
//! tetrahedron 10, hexahedron 12, prism 13, pyramid 14, then their 0-based
//! nodes and an optional index), the points and, for each marker, the
//! elements of its boundary.
//!
//! It is built like the CGNS importer builds its meshes, from the same
//! sections: the elements are the cells in the order of the file, a cell that
//! is inside out is turned round, each marker is a patch named after its tag
//! (a `wall` or a `symmetry` when the name says so) and a 2-D mesh is
//! extruded across its flat axis into prisms and hexahedra with an `empty`
//! `frontAndBackPlanes` patch. The boundary conditions of SU2 live in its
//! configuration file, not in the mesh, so they are not read.
//!
//! Several zones, periodic markers and files whose counts disagree with their
//! records are errors that say so.

use vortia_core::Vec3;
use vortia_foamfile::RawPolyMesh;

use crate::cgns::{
    BAR_2, HEXA_8, PENTA_6, PYRA_5, QUAD_4, Section, TETRA_4, TRI_3, mesh_of_sections,
};
use crate::error::{MeshError, Result};
use crate::fluent::{Kind, Options};

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(MeshError::Invalid(message.into()))
}

/// The largest number of elements or points a file may declare.
const MAX_RECORDS: usize = 50_000_000;

/// An SU2 element type as the CGNS type the mesh builder knows, and how many
/// nodes it has.
fn element(kind: i64) -> Result<(i64, usize)> {
    Ok(match kind {
        3 => (BAR_2, 2),
        5 => (TRI_3, 3),
        9 => (QUAD_4, 4),
        10 => (TETRA_4, 4),
        12 => (HEXA_8, 8),
        13 => (PENTA_6, 6),
        14 => (PYRA_5, 5),
        other => return invalid(format!("SU2 element type {other} is not supported")),
    })
}

/// The non-empty lines of the file, without their `%` comments, as the
/// records they hold.
struct Records<'a> {
    lines: Vec<(usize, &'a str)>,
    at: usize,
}

impl<'a> Records<'a> {
    fn new(text: &'a str) -> Self {
        let lines = text
            .lines()
            .enumerate()
            .map(|(i, l)| (i + 1, l.split('%').next().unwrap_or("").trim()))
            .filter(|(_, l)| !l.is_empty())
            .collect();
        Self { lines, at: 0 }
    }

    fn next(&mut self) -> Option<(usize, &'a str)> {
        let line = self.lines.get(self.at).copied();
        self.at += 1;
        line
    }

    fn left(&self) -> usize {
        self.lines.len().saturating_sub(self.at)
    }
}

/// A keyword line: `NAME= value`.
fn keyword(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    Some((name.trim(), value.trim()))
}

/// The count that follows a keyword (the first number of the line).
fn count(at: usize, name: &str, value: &str, records: &Records<'_>) -> Result<usize> {
    let n = value
        .split_whitespace()
        .next()
        .and_then(|t| t.parse::<usize>().ok())
        .ok_or_else(|| MeshError::Invalid(format!("line {at}: {name} needs a count")))?;
    if n > MAX_RECORDS || n > records.left() {
        return invalid(format!(
            "line {at}: {name} declares {n} records, but the file has {} lines left",
            records.left()
        ));
    }
    Ok(n)
}

/// One element line: its type and its nodes, which are checked against the
/// number of points once it is known (an index after them is ignored).
fn read_element(at: usize, line: &str) -> Result<(i64, Vec<usize>)> {
    let mut fields = line.split_whitespace();
    let kind = fields
        .next()
        .and_then(|t| t.parse::<i64>().ok())
        .ok_or_else(|| MeshError::Invalid(format!("line {at}: an element has no type")))?;
    let (cgns, size) = element(kind)?;
    let mut nodes = Vec::with_capacity(size);
    for _ in 0..size {
        let node = fields
            .next()
            .and_then(|t| t.parse::<usize>().ok())
            .ok_or_else(|| {
                MeshError::Invalid(format!("line {at}: an element needs {size} node numbers"))
            })?;
        nodes.push(node);
    }
    Ok((cgns, nodes))
}

/// The kind of patch a marker's name suggests.
fn kind_of(name: &str) -> Kind {
    let lower = name.to_lowercase();
    if lower.contains("wall") {
        Kind::Wall
    } else if lower.contains("symmetry") {
        Kind::Symmetry
    } else {
        Kind::Patch
    }
}

/// An SU2 mesh as the mesh `gmshToFoam` or `fluentMeshToFoam` would make of
/// the same elements.
pub fn su2_to_foam(text: &str, options: Options) -> Result<RawPolyMesh> {
    let mut records = Records::new(text);
    let mut dimension = None;
    let mut cells: Vec<(i64, Vec<usize>)> = Vec::new();
    let mut points: Vec<Vec3> = Vec::new();
    let mut markers: Vec<(String, Vec<Vec<usize>>)> = Vec::new();
    let mut declared_elements = None;

    while let Some((at, line)) = records.next() {
        let Some((name, value)) = keyword(line) else {
            return invalid(format!(
                "line {at}: expected a keyword such as NELEM=, found {line}"
            ));
        };
        match name {
            "NDIME" => {
                dimension = match value.split_whitespace().next() {
                    Some("2") => Some(2),
                    Some("3") => Some(3),
                    _ => return invalid(format!("line {at}: NDIME must be 2 or 3")),
                };
            }
            "NZONE" => {
                if value.split_whitespace().next() != Some("1") {
                    return invalid("a mesh of several zones is not supported");
                }
            }
            "IZONE" => {}
            "NELEM" => {
                let n = count(at, name, value, &records)?;
                declared_elements = Some(n);
                // The points are not read yet: every node is checked against
                // the count once NPOIN= is known.
                for _ in 0..n {
                    let Some((line_at, line)) = records.next() else {
                        return invalid(format!("line {at}: the elements end too soon"));
                    };
                    cells.push(read_element(line_at, line)?);
                }
            }
            "NPOIN" => {
                let n = count(at, name, value, &records)?;
                let dim = dimension
                    .ok_or_else(|| MeshError::Invalid(format!("line {at}: NDIME= comes first")))?;
                points.reserve(n);
                for _ in 0..n {
                    let Some((line_at, line)) = records.next() else {
                        return invalid(format!("line {at}: the points end too soon"));
                    };
                    let mut xyz = [0.0_f64; 3];
                    let mut fields = line.split_whitespace();
                    for slot in xyz.iter_mut().take(dim) {
                        *slot = fields
                            .next()
                            .and_then(|t| t.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                            .ok_or_else(|| {
                                MeshError::Invalid(format!(
                                    "line {line_at}: a point needs {dim} finite coordinates"
                                ))
                            })?;
                    }
                    points.push(Vec3::new(xyz[0], xyz[1], xyz[2]));
                }
            }
            "NMARK" => {}
            "MARKER_TAG" => markers.push((value.to_owned(), Vec::new())),
            "MARKER_ELEMS" => {
                let n = count(at, name, value, &records)?;
                let Some(marker) = markers.last_mut() else {
                    return invalid(format!("line {at}: MARKER_ELEMS= comes before MARKER_TAG="));
                };
                for _ in 0..n {
                    let Some((line_at, line)) = records.next() else {
                        return invalid(format!("line {at}: the marker's elements end too soon"));
                    };
                    marker.1.push(read_element(line_at, line)?.1);
                }
            }
            "NPERIODIC" | "PERIODIC_INDEX" | "PERIODIC_TRANSFORM" => {
                return invalid("a mesh with periodic markers is not supported");
            }
            _ => {}
        }
    }

    let Some(dimension) = dimension else {
        return invalid("the file has no NDIME=: is it an SU2 mesh?");
    };
    if declared_elements.is_none() || points.is_empty() {
        return invalid("the file has no elements or no points: is it an SU2 mesh?");
    }
    let n_points = points.len();
    let in_range = |nodes: &[usize]| nodes.iter().all(|&n| n < n_points);
    if !cells.iter().all(|(_, nodes)| in_range(nodes))
        || !markers.iter().all(|(_, f)| f.iter().all(|n| in_range(n)))
    {
        return invalid(format!(
            "an element uses a node numbered {n_points} or more"
        ));
    }

    let mut sections = vec![Section {
        name: "fluid".into(),
        cells,
        faces: Vec::new(),
    }];
    sections.extend(markers.into_iter().map(|(name, faces)| Section {
        name,
        cells: Vec::new(),
        faces,
    }));
    mesh_of_sections(points, &sections, dimension, &|name| kind_of(name), options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MeshGeometry, PolyMesh};

    fn mesh(text: &str, options: Options) -> Result<PolyMesh> {
        PolyMesh::from_raw(su2_to_foam(text, options)?)
    }

    fn volume(mesh: &PolyMesh) -> f64 {
        MeshGeometry::compute(mesh).total_volume()
    }

    const RECTANGLE: &str = "% two quadrilaterals\nNDIME= 2\nNELEM= 2\n\
        9 0 1 4 3 0\n9 1 2 5 4 1\nNPOIN= 6\n0 0 0\n1 0 1\n2 0 2\n0 1 3\n1 1 4\n2 1 5\n\
        NMARK= 2\nMARKER_TAG= lower_wall\nMARKER_ELEMS= 2\n3 0 1\n3 1 2\n\
        MARKER_TAG= farfield\nMARKER_ELEMS= 4\n3 2 5\n3 5 4\n3 4 3\n3 3 0\n";

    #[test]
    fn a_flat_mesh_is_extruded_with_its_markers_as_patches() {
        let options = Options {
            thickness: Some(0.1),
            ..Options::default()
        };
        let m = mesh(RECTANGLE, options).unwrap();
        // Two unit squares, a tenth thick.
        assert!((volume(&m) - 0.2).abs() < 1e-12);
        let names: Vec<_> = m.patches().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["lower_wall", "farfield", "frontAndBackPlanes"]);
        assert_eq!(m.patches().first().map(|p| p.size), Some(2));
        assert_eq!(m.patches().get(1).map(|p| p.size), Some(4));
        assert_eq!(m.patches().get(2).map(|p| p.size), Some(4));
    }

    #[test]
    fn a_cell_written_inside_out_is_turned_round() {
        let text = "NDIME= 3\nNELEM= 1\n12 0 1 2 3 4 5 6 7\nNPOIN= 8\n\
            0 0 0\n0 1 0\n1 1 0\n1 0 0\n0 0 1\n0 1 1\n1 1 1\n1 0 1\n\
            NMARK= 1\nMARKER_TAG= box\nMARKER_ELEMS= 6\n9 0 1 2 3\n9 4 5 6 7\n\
            9 0 1 5 4\n9 1 2 6 5\n9 2 3 7 6\n9 3 0 4 7\n";
        let m = mesh(text, Options::default()).unwrap();
        assert!((volume(&m) - 1.0).abs() < 1e-12);
        assert_eq!(m.patches().len(), 1);
        assert_eq!(m.patches().first().map(|p| p.size), Some(6));
    }

    #[test]
    fn the_scale_multiplies_the_coordinates() {
        let options = Options {
            scale: 2.0,
            thickness: Some(0.1),
            ..Options::default()
        };
        let m = mesh(RECTANGLE, options).unwrap();
        // The thickness is in the file's units: the scale applies to it too.
        assert!((volume(&m) - 0.2 * 8.0).abs() < 1e-9);
    }

    #[test]
    fn a_bad_file_is_an_error_that_says_what_is_wrong() {
        let cases = [
            ("", "NDIME"),
            ("NDIME= 4\n", "NDIME must be 2 or 3"),
            ("NDIME= 2\nNZONE= 2\n", "several zones"),
            ("NDIME= 2\nNPERIODIC= 1\n", "periodic"),
            ("NDIME= 2\nNELEM= 100000\n", "declares"),
            (
                "NDIME= 2\nNELEM= 1\n9 0 1 2\nNPOIN= 1\n0 0\n",
                "node numbers",
            ),
            ("NDIME= 2\nNELEM= 1\n7 0 1 2\nNPOIN= 1\n0 0\n", "type 7"),
            (
                "NDIME= 2\nNELEM= 1\n5 0 1 9\nNPOIN= 3\n0 0\n1 0\n0 1\n",
                "numbered 3 or more",
            ),
            (
                "NDIME= 2\nNELEM= 1\n5 0 1 2\nNPOIN= 3\n0 0\n1 NaN\n0 1\n",
                "finite",
            ),
            ("NELEM= 1\n5 0 1 2\nNPOIN= 3\n0 0\n1 0\n0 1\n", "NDIME"),
            ("this is not a mesh\n", "keyword"),
            ("NDIME= 2\nMARKER_ELEMS= 1\n3 0 1\n", "MARKER_TAG"),
            (
                "NDIME= 2\nNELEM= 1\n5 0 1 2\nNPOIN= 3\n0 0\n1 0\n",
                "declares",
            ),
        ];
        for (text, wanted) in cases {
            let error = su2_to_foam(text, Options::default())
                .unwrap_err()
                .to_string();
            assert!(error.contains(wanted), "{text:?}: {error}");
        }
    }

    #[test]
    fn a_degenerate_flat_cell_is_refused() {
        let text = "NDIME= 2\nNELEM= 1\n5 0 1 2\nNPOIN= 3\n0 0\n1 0\n2 0\n";
        assert!(su2_to_foam(text, Options::default()).is_err());
    }
}
