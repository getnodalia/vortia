//! A Fluent case in the common file format (`.cas.h5`, `.msh.h5`) as the files of a `polyMesh`.
//!
//! The mesh is read from the HDF5 file (`vortia_h5`, our own reader) into what the `.msh` reader
//! gathers, and the same conversion then builds the mesh, so a case and its `.msh` give the same
//! result. The layout follows `meshes/<n>/...`: `nodes/coords/<zone>` (points, one row each),
//! `faces/nodes/<zone>/{nnodes,nodes}` with `faces/c0/<zone>` and `faces/c1/<zone>` (the cells
//! each face separates, counted from one), `cells/ctype/<zone>` for mixed cells, and a
//! `zoneTopology` group under `nodes`, `faces` and `cells` with the zones' ids, first and last
//! number, type and name.
//!
//! Written from the published description of the format and checked on files this project
//! made; a dataset that is not where it is looked for is named in the error, together with
//! what the group holds, so that a file laid out differently says how.

use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::RawPolyMesh;
use vortia_h5::{Dataset, File, H5Error};

use crate::error::{MeshError, Result};
use crate::fluent::{Fluent, Options, convert, validate};

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(MeshError::Invalid(message.into()))
}

fn from_h5(e: H5Error) -> MeshError {
    MeshError::Invalid(format!("the HDF5 file: {e}"))
}

/// The name of a face zone type, by Fluent's number.
fn face_zone_type(code: i64) -> &'static str {
    match code {
        2 => "interior",
        3 => "wall",
        4 => "pressure-inlet",
        5 => "pressure-outlet",
        7 => "symmetry",
        9 => "pressure-far-field",
        10 => "velocity-inlet",
        14 => "fan",
        20 => "mass-flow-inlet",
        24 => "interface",
        36 => "outflow",
        37 => "axis",
        // Periodic, shadow and hanging-node zones carry no boundary of their own.
        _ => "",
    }
}

fn dataset<'f>(file: &'f File, path: &str) -> Result<Dataset<'f>> {
    file.dataset(path).map_err(|e| match e {
        H5Error::NotFound(_) => {
            let parent = path.rsplit_once('/').map_or("/", |(p, _)| p);
            let held = file.list(parent).unwrap_or_default().join(", ");
            MeshError::Invalid(format!(
                "the case has no {path} (the group holds: {})",
                if held.is_empty() { "nothing" } else { &held }
            ))
        }
        other => from_h5(other),
    })
}

fn ints(file: &File, path: &str) -> Result<Vec<i64>> {
    dataset(file, path)?.read_i64().map_err(from_h5)
}

/// The zone ids of a group, in order: its children are named by them.
fn zone_ids(file: &File, group: &str) -> Result<Vec<i64>> {
    let mut ids: Vec<i64> = file
        .list(group)
        .map_err(from_h5)?
        .iter()
        .filter_map(|n| n.parse().ok())
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

/// A zone's first and last number, type and name, from a `zoneTopology` group.
struct Zones {
    id: Vec<i64>,
    min: Vec<i64>,
    max: Vec<i64>,
    kind: Vec<i64>,
    name: Vec<String>,
}

impl Zones {
    fn read(file: &File, group: &str) -> Result<Self> {
        let at = |leaf: &str| format!("{group}/zoneTopology/{leaf}");
        let id = ints(file, &at("id"))?;
        let min = ints(file, &at("minId"))?;
        let max = ints(file, &at("maxId"))?;
        let kind = if file.exists(&at("zoneType")) {
            ints(file, &at("zoneType"))?
        } else {
            Vec::new()
        };
        let name = if file.exists(&at("name")) {
            dataset(file, &at("name"))?
                .read_strings()
                .map_err(from_h5)?
        } else {
            Vec::new()
        };
        let name = match name.as_slice() {
            [names] if id.len() > 1 => names.split(';').map(str::to_owned).collect(),
            _ => name,
        };
        if min.len() != id.len() || max.len() != id.len() {
            return invalid(format!(
                "{group}/zoneTopology lists zones of different counts"
            ));
        }
        Ok(Self {
            id,
            min,
            max,
            kind,
            name,
        })
    }

    fn rows(&self) -> impl Iterator<Item = (usize, i64, i64, i64)> + '_ {
        (0..self.id.len())
            .filter_map(|i| Some((i, *self.id.get(i)?, *self.min.get(i)?, *self.max.get(i)?)))
    }
}

fn expand_neighbours(
    zones: &[(usize, i64, i64, i64)],
    sides: &[i64],
    values: &[i64],
    count: usize,
) -> Result<Vec<i64>> {
    if zones.len() != sides.len() {
        return invalid("missing face adjacency metadata");
    }
    let mut expanded = Vec::new();
    let mut input = values.iter();
    for &(row, _, first, last) in zones {
        if first != expanded.len() as i64 + 1 || last < first || last > count as i64 {
            return invalid("overlapping or incomplete face ranges");
        }
        let side = *sides
            .get(row)
            .ok_or_else(|| MeshError::Invalid("missing side".into()))?;
        for _ in first..=last {
            let other = if side == 0 && values.len() != count {
                0
            } else {
                *input
                    .next()
                    .ok_or_else(|| MeshError::Invalid("short neighbour list".into()))?
            };
            if side < 0 || other < 0 || (side == 0) != (other == 0) {
                return invalid("inconsistent neighbour list");
            }
            expanded.push(other);
        }
    }
    if expanded.len() != count || input.next().is_some() {
        return invalid("incorrect neighbour count");
    }
    Ok(expanded)
}

/// What a case holds, as the `.msh` reader gathers it.
pub(crate) fn read(file: &File) -> Result<Fluent> {
    let mesh = file
        .list("/meshes")
        .map_err(from_h5)?
        .into_iter()
        .find(|n| n.parse::<u32>().is_ok())
        .map(|n| format!("/meshes/{n}"))
        .ok_or_else(|| MeshError::Invalid("the file has no mesh under /meshes".into()))?;
    let mut f = Fluent::default();

    // Points: each zone's rows, in the order of their first number.
    let mut coords: Vec<(i64, i64)> = Vec::new();
    let node_zones = Zones::read(file, &format!("{mesh}/nodes")).ok();
    for id in zone_ids(file, &format!("{mesh}/nodes/coords"))? {
        let first = node_zones
            .as_ref()
            .and_then(|z| z.rows().find(|r| r.1 == id).map(|r| r.2))
            .unwrap_or(id);
        coords.push((first, id));
    }
    coords.sort_unstable();
    for (_, id) in coords {
        let data = dataset(file, &format!("{mesh}/nodes/coords/{id}"))?;
        let components = match data.shape.as_slice() {
            [_, c] if *c == 2 || *c == 3 => usize::try_from(*c).unwrap_or(3),
            _ => {
                return invalid(format!(
                    "the points of zone {id} are not rows of 2 or 3 numbers"
                ));
            }
        };
        if f.dimension == 0 {
            f.dimension = components as i64;
        }
        let values = data.read_f64().map_err(from_h5)?;
        for row in values.chunks(components) {
            let at = |i: usize| row.get(i).copied().unwrap_or(0.0);
            f.points.push(Vec3::new(at(0), at(1), at(2)));
        }
    }
    if f.points.is_empty() {
        return invalid("the case has no points");
    }

    // Faces, numbered across the zones as the file numbers them.
    let faces = Zones::read(file, &format!("{mesh}/faces"))?;
    let n_faces = faces
        .rows()
        .map(|r| r.3)
        .max()
        .and_then(|m| usize::try_from(m).ok())
        .ok_or_else(|| MeshError::Invalid("the case has no faces".into()))?;
    if n_faces > 1 << 28 {
        return invalid("the case has too many faces");
    }
    // A serial Fluent partition may hold the complete face list across zones.
    // In that layout c1 contains only faces with a second adjacent cell.
    let parts = zone_ids(file, &format!("{mesh}/faces/nodes"))?;
    let packed = if let [part] = parts.as_slice()
        && file.exists(&format!("{mesh}/faces/zoneTopology/c1"))
    {
        let path = |leaf: &str| format!("{mesh}/faces/{leaf}/{part}");
        let sizes = ints(file, &format!("{}/nnodes", path("nodes")))?;
        let labels = ints(file, &format!("{}/nodes", path("nodes")))?;
        let c0 = ints(file, &path("c0"))?;
        let c1 = if file.exists(&path("c1")) {
            ints(file, &path("c1"))?
        } else {
            Vec::new()
        };
        let sides = ints(file, &format!("{mesh}/faces/zoneTopology/c1"))?;
        if sizes.len() != n_faces || c0.len() != n_faces {
            return invalid("incomplete packed face table");
        }
        let mut zones: Vec<_> = faces.rows().collect();
        zones.sort_unstable_by_key(|r| r.2);
        let c1 = expand_neighbours(&zones, &sides, &c1, n_faces)?;
        let mut offsets = vec![0usize];
        let mut total = 0usize;
        for &size in &sizes {
            total = usize::try_from(size)
                .ok()
                .and_then(|v| total.checked_add(v))
                .filter(|&v| v <= labels.len())
                .ok_or_else(|| MeshError::Invalid("invalid face offsets".into()))?;
            offsets.push(total);
        }
        if total != labels.len() {
            return invalid("unused face node labels");
        }
        Some((sizes, labels, c0, c1, offsets))
    } else {
        None
    };
    f.faces = vec![Vec::new(); n_faces];
    f.owner = vec![-1; n_faces];
    f.neighbour = vec![-1; n_faces];
    for (row, id, first, last) in faces.rows() {
        let at = |leaf: &str| format!("{mesh}/faces/{leaf}/{id}");
        if first < 1 || last < first {
            return invalid(format!("invalid face zone {id}"));
        }
        let first_face = usize::try_from(first - 1)
            .map_err(|_| MeshError::Invalid("invalid first face".into()))?;
        let end =
            usize::try_from(last).map_err(|_| MeshError::Invalid("invalid last face".into()))?;
        let count = end - first_face;
        let (sizes, labels, c0, c1) = if let Some((sizes, labels, c0, c1, offsets)) = &packed {
            let bounds = || MeshError::Invalid("face range outside partition".into());
            let lo = *offsets.get(first_face).ok_or_else(bounds)?;
            let hi = *offsets.get(end).ok_or_else(bounds)?;
            let rows = |v: &Vec<i64>| {
                v.get(first_face..end)
                    .map(<[i64]>::to_vec)
                    .ok_or_else(bounds)
            };
            (
                rows(sizes)?,
                labels.get(lo..hi).ok_or_else(bounds)?.to_vec(),
                rows(c0)?,
                rows(c1)?,
            )
        } else {
            (
                ints(file, &format!("{mesh}/faces/nodes/{id}/nnodes"))?,
                ints(file, &format!("{mesh}/faces/nodes/{id}/nodes"))?,
                ints(file, &at("c0"))?,
                ints(file, &at("c1"))?,
            )
        };
        if sizes.len() != count || c0.len() != count || c1.len() != count {
            return invalid(format!(
                "face zone {id} holds a different number of faces than it declares"
            ));
        }
        let mut next = labels.iter();
        for (k, &size) in sizes.iter().enumerate() {
            let size = usize::try_from(size)
                .ok()
                .filter(|&s| {
                    if f.dimension == 2 {
                        s == 2
                    } else {
                        (3..=labels.len()).contains(&s)
                    }
                })
                .ok_or_else(|| {
                    MeshError::Invalid(format!("face {} has a bad size", first_face + k + 1))
                })?;
            let mut vertices = Vec::with_capacity(size);
            for _ in 0..size {
                let label = next.next().copied().ok_or_else(|| {
                    MeshError::Invalid(format!(
                        "face zone {id} has fewer points than its faces need"
                    ))
                })?;
                if label < 1 || label as u64 > f.points.len() as u64 {
                    return invalid("node outside mesh");
                }
                vertices.push(usize::try_from(label - 1).map_err(|_| {
                    MeshError::Invalid(format!("face {} has a point {label}", first_face + k + 1))
                })?);
            }
            let slot = first_face + k;
            if let (Some(v), Some(n), Some(o), Some(&a), Some(&b)) = (
                f.faces.get_mut(slot),
                f.neighbour.get_mut(slot),
                f.owner.get_mut(slot),
                c0.get(k),
                c1.get(k),
            ) {
                if a < 0 || b < 0 || (a == 0 && b == 0) {
                    return invalid("invalid face adjacency");
                }
                *v = vertices;
                // As in the `.msh` file: the first cell is the neighbour, the second the owner.
                *n = a - 1;
                *o = b - 1;
            }
        }
        if next.next().is_some() {
            return invalid("excess face labels");
        }
        f.face_groups.push((id, first, last));
        let type_name = faces.kind.get(row).map_or("", |&c| face_zone_type(c));
        f.zone_type.insert(id, type_name.to_owned());
        let name = faces
            .name
            .get(row)
            .map(|n| validate(n))
            .filter(|n| !n.is_empty());
        f.zone_name
            .insert(id, name.unwrap_or_else(|| format!("zone_{id}")));
    }

    // Cells: one type each.
    let cells = Zones::read(file, &format!("{mesh}/cells"))?;
    let n_cells = cells
        .rows()
        .map(|r| r.3)
        .max()
        .and_then(|m| usize::try_from(m).ok())
        .ok_or_else(|| MeshError::Invalid("the case has no cells".into()))?;
    if n_cells > 1 << 28 {
        return invalid("the case has too many cells");
    }
    f.model = vec![0; n_cells];
    let uniform = file.exists(&format!("{mesh}/cells/zoneTopology/cellType"));
    for (row, id, first, last) in cells.rows() {
        let wanted = usize::try_from(first - 1)
            .ok()
            .zip(usize::try_from(last).ok())
            .filter(|(a, b)| a <= b && *b <= n_cells)
            .ok_or_else(|| MeshError::Invalid(format!("cell zone {id} has a bad range")))?;
        let types = format!("{mesh}/cells/ctype/{id}");
        if file.exists(&types) {
            let mixed = ints(file, &types)?;
            if mixed.len() != wanted.1 - wanted.0 {
                return invalid(format!(
                    "cell zone {id} holds a different number of cells than it declares"
                ));
            }
            for (slot, &m) in f.model.iter_mut().skip(wanted.0).zip(&mixed) {
                *slot = m;
            }
        } else if uniform {
            let element = ints(file, &format!("{mesh}/cells/zoneTopology/cellType"))?
                .get(row)
                .copied()
                .unwrap_or(0);
            for slot in f.model.iter_mut().take(wanted.1).skip(wanted.0) {
                *slot = element;
            }
        } else {
            return invalid(format!(
                "the case does not say the type of the cells of zone {id} (no {types} nor cellType)"
            ));
        }
        f.cell_groups.push((id, first, last));
        let name = cells
            .name
            .get(row)
            .map(|n| validate(n))
            .filter(|n| !n.is_empty());
        f.zone_name
            .insert(id, name.unwrap_or_else(|| format!("zone_{id}")));
        f.zone_type.insert(id, "fluid".to_owned());
    }
    Ok(f)
}

/// A Fluent case or mesh in the common file format as the mesh `fluentMeshToFoam` makes of it.
pub fn cff_to_foam(path: &Path, options: Options) -> Result<RawPolyMesh> {
    let file = File::open(path).map_err(from_h5)?;
    convert(read(&file)?, options)
}

/// A single-part, first-phase Fluent data file. This is a read-only
/// association, never a request to execute the case settings.
#[derive(Clone, Debug)]
pub struct SavedFields {
    pub path: std::path::PathBuf,
    pub case_name: String,
    pub names: Vec<String>,
}

const CELL_DATA: &str = "/results/1/phase-1/cells";

fn declared_case(file: &File) -> Result<String> {
    let names = dataset(file, "/settings/Case File")?
        .read_strings()
        .map_err(from_h5)?;
    let [name] = names.as_slice() else {
        return invalid("expected one referenced case");
    };
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    if !name.to_ascii_lowercase().ends_with(".cas.h5") {
        return invalid("invalid case reference");
    }
    Ok(name.to_owned())
}

impl SavedFields {
    pub fn inspect(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(from_h5)?;
        let case_name = declared_case(&file)?;
        let mut names = Vec::new();
        for name in file.list(CELL_DATA).map_err(from_h5)? {
            if !name.starts_with("SV_")
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                continue;
            }
            let group = format!("{CELL_DATA}/{name}");
            if file.list(&group).map_err(from_h5)? != ["1"] {
                continue;
            }
            let field = dataset(&file, &format!("{group}/1"))?;
            if matches!(field.shape.as_slice(), [_] | [_, 1])
                && matches!(field.dtype, vortia_h5::DType::Float { .. })
            {
                names.push(name);
            }
        }
        names.sort();
        if names.is_empty() {
            return invalid("no supported scalar cell fields");
        }
        Ok(Self {
            path: path.to_owned(),
            case_name,
            names,
        })
    }

    pub fn matches(&self, case: &Path) -> bool {
        self.path.parent() == case.parent()
            && case
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(&self.case_name))
    }

    /// Check the data file again at read time. Never use an embedded path to open a file.
    pub fn scalar(&self, case: &Path, name: &str, cells: usize) -> Result<Vec<f64>> {
        if !self.matches(case)
            || !self.names.iter().any(|s| s == name)
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return invalid("field or case mismatch");
        }
        let file = File::open(&self.path).map_err(from_h5)?;
        if declared_case(&file)? != self.case_name {
            return invalid("the recorded case has changed");
        }
        let group = format!("{CELL_DATA}/{name}");
        if file.list(&group).map_err(from_h5)? != ["1"] {
            return invalid("expected one field partition");
        }
        let path = format!("{group}/1");
        let field = dataset(&file, &path)?;
        if !matches!(field.shape.as_slice(), [_] | [_, 1])
            || field.len() != cells as u64
            || cells == 0
        {
            return invalid("field and mesh cell counts differ");
        }
        let attrs = file.attributes(&path).map_err(from_h5)?;
        for (attr, expected) in [("minId", 1), ("maxId", cells as i64)] {
            if let Some(a) = attrs.iter().find(|a| a.name == attr)
                && a.read_i64().map_err(from_h5)? != [expected]
            {
                return invalid("field and mesh cell ranges differ");
            }
        }
        let values = field.read_f64().map_err(from_h5)?;
        if values.len() != cells || values.iter().any(|v| !v.is_finite()) {
            return invalid("invalid or incomplete scalar field");
        }
        Ok(values)
    }

    /// Join the archived scalars to cell centres from the matching mesh.
    /// Omit the artificial extrusion coordinate of planar meshes.
    pub fn export_table(&self, case: &Path, output: &Path) -> std::io::Result<()> {
        use std::io::Error;

        let invalid_data = |e: MeshError| Error::new(std::io::ErrorKind::InvalidData, e);
        let saved = Self::inspect(&self.path).map_err(invalid_data)?;
        if !saved.matches(case) || saved.case_name != self.case_name || saved.names != self.names {
            return Err(Error::other("archive selection changed or case mismatch"));
        }
        let (planar, centres) = archive_centres(case).map_err(invalid_data)?;
        // Bound additional storage for the wide table. Single-field export remains available.
        if centres.len().saturating_mul(saved.names.len()) > 32 * 1024 * 1024 {
            return Err(Error::other("table exceeds 32M values; export one field"));
        }
        let mut columns = Vec::new();
        for name in &saved.names {
            let values = saved
                .scalar(case, name, centres.len())
                .map_err(|e| Error::other(format!("{name}: {e}")))?;
            columns.push((name.as_str(), values));
        }
        write_table(output, planar, &centres, &columns)
    }

    /// Save a single field in original Fluent cell order, before display rounding.
    pub fn export_csv(
        &self,
        case: &Path,
        name: &str,
        cells: usize,
        output: &Path,
    ) -> std::io::Result<()> {
        let values = self
            .scalar(case, name, cells)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
        write_csv(output, name, &values)
    }
}

fn archive_centres(case: &Path) -> Result<(bool, Vec<Vec3>)> {
    let source = read(&File::open(case).map_err(from_h5)?)?;
    let planar = source.dimension == 2;
    let mesh = crate::PolyMesh::from_raw(convert(source, Options::default())?)?;
    let geometry = crate::MeshGeometry::compute(&mesh);
    if geometry
        .cell_volumes
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
    {
        return invalid("invalid cell volume");
    }
    Ok((planar, geometry.cell_centres))
}

fn write_table(
    output: &Path,
    planar: bool,
    centres: &[Vec3],
    columns: &[(&str, Vec<f64>)],
) -> std::io::Result<()> {
    use std::io::{ErrorKind, Write};

    if centres.is_empty()
        || columns.is_empty()
        || centres
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite())
        || columns.iter().any(|(_, values)| {
            values.len() != centres.len() || values.iter().any(|v| !v.is_finite())
        })
    {
        return Err(ErrorKind::InvalidData.into());
    }
    save_csv(output, |writer| {
        write!(writer, "archived_cell_id,x,y")?;
        if !planar {
            write!(writer, ",z")?;
        }
        for (name, _) in columns {
            write!(writer, ",{name}")?;
        }
        writeln!(writer)?;
        for (i, p) in centres.iter().enumerate() {
            write!(writer, "{},{},{}", i + 1, p.x, p.y)?;
            if !planar {
                write!(writer, ",{}", p.z)?;
            }
            for (_, values) in columns {
                let v = values.get(i).ok_or(ErrorKind::InvalidData)?;
                write!(writer, ",{v}")?;
            }
            writeln!(writer)?;
        }
        Ok(())
    })
}

fn write_csv(output: &Path, name: &str, values: &[f64]) -> std::io::Result<()> {
    use std::io::{ErrorKind, Write};

    if !name.starts_with("SV_")
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || values.is_empty()
        || values.iter().any(|v| !v.is_finite())
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    save_csv(output, |writer| {
        writeln!(writer, "cell_id,{name}")?;
        for (i, value) in values.iter().enumerate() {
            writeln!(writer, "{},{value}", i + 1)?;
        }
        Ok(())
    })
}

fn save_csv(
    output: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::{BufWriter, Error, ErrorKind, Write};

    if !output
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    let file = std::fs::File::create_new(output)?;
    let result = (move || -> std::result::Result<(), Error> {
        let mut writer = BufWriter::new(file);
        write(&mut writer)?;
        writer.flush()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(output);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_preserves_ids_precision_and_existing_files() {
        let dir = std::env::temp_dir().join(format!("vortia-cff-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("field.csv");
        let values = [1.0000000000000002, -2.5];
        assert!(write_csv(&dir.join("field.h5"), "SV_P", &values).is_err());
        assert!(write_csv(&path, "SV_P,extra", &values).is_err());
        assert!(write_csv(&path, "SV_P", &[f64::NAN]).is_err());
        assert!(write_csv(&path, "SV_P", &[]).is_err());
        assert!(!path.exists());
        write_csv(&path, "SV_P", &values).unwrap();
        assert!(write_csv(&path, "SV_T", &[0.0]).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "cell_id,SV_P\n1,1.0000000000000002\n2,-2.5\n"
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn planar_table_aligns_columns_and_rejects_partial_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("all.csv");
        let points = [Vec3::new(1.0, 0.0, 0.2), Vec3::new(3.0, 2.0, 0.2)];
        let columns = [("SV_A", vec![8.0, 9.0]), ("SV_B", vec![2.0, -3.0])];
        assert!(write_table(&path, true, &points, &[("SV_A", vec![1.0])]).is_err());
        assert!(!path.exists());
        write_table(&path, true, &points, &columns).unwrap();
        assert!(write_table(&path, false, &points, &columns).is_err());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "archived_cell_id,x,y,SV_A,SV_B\n1,1,0,8,2\n2,3,2,9,-3\n"
        );
    }

    #[test]
    fn result_names_do_not_cross_design_points() {
        let data = SavedFields {
            path: "a/step.dat.h5".into(),
            case_name: "part.cas.h5".into(),
            names: vec![],
        };
        assert!(data.matches(Path::new("a/PART.cas.h5")));
        assert!(!data.matches(Path::new("b/part.cas.h5")));
        assert!(!data.matches(Path::new("a/other.cas.h5")));
    }

    #[test]
    fn packed_neighbours_follow_ranges_and_skip_boundary_faces() {
        let zones = [(1, 10, 1, 1), (0, 11, 2, 3), (2, 12, 4, 4)];
        let sides = [0, 5, 5];
        for v in [&[7, 8][..], &[7, 0, 0, 8]] {
            assert_eq!(
                expand_neighbours(&zones, &sides, v, 4).unwrap(),
                [7, 0, 0, 8]
            );
        }
        for v in [&[7][..], &[7, 8, 2], &[7, 9, 0, 8]] {
            assert!(expand_neighbours(&zones, &sides, v, 4).is_err());
        }
        assert!(expand_neighbours(&zones, &sides, &[7, 8], 5).is_err());
    }
}
