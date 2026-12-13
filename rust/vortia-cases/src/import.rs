//! A new steady, laminar case on a mesh with explicitly assigned flow boundaries.
use std::path::Path;

use vortia_foamfile::RawPolyMesh;

use crate::files::{self, File, header};
use crate::{CaseError, Created, MAX_CELLS, Result};

/// Preserve the source mesh topology. Only create a previously absent folder.
pub fn create_from_mesh(
    dir: &Path,
    mut mesh: RawPolyMesh,
    inlet: &str,
    outlet: &str,
    velocity: [f64; 3],
    nu: f64,
) -> Result<Created> {
    let invalid = |why: &str| CaseError::Invalid(why.into());
    let cells = mesh
        .owner
        .iter()
        .chain(&mesh.neighbour)
        .max()
        .map_or(0, |i| i.saturating_add(1));
    if cells == 0 || cells as u64 > MAX_CELLS {
        return Err(invalid("Invalid mesh cell count"));
    }
    if !nu.is_finite() || nu <= 0.0 || velocity.iter().any(|v| !v.is_finite()) {
        return Err(invalid("Invalid viscosity or inlet velocity"));
    }
    let eligible = |name: &str| {
        mesh.patches.iter().any(|p| {
            p.name == name && p.n_faces > 0 && matches!(p.kind.as_str(), "wall" | "patch")
        })
    };
    if inlet == outlet || !eligible(inlet) || !eligible(outlet) {
        return Err(invalid("Choose distinct inlet and outlet patches"));
    }
    let [x, y, z] = velocity;
    let speed = format!("({x} {y} {z})");
    let mut u = format!(
        "{}dimensions [0 1 -1 0 0 0 0];\ninternalField uniform {speed};\nboundaryField\n{{\n",
        header("volVectorField", "0", "U")
    );
    let mut p = format!(
        "{}dimensions [0 2 -2 0 0 0 0];\ninternalField uniform 0;\nboundaryField\n{{\n",
        header("volScalarField", "0", "p")
    );
    let inlet_value = format!("fixedValue; value uniform {speed}");
    let mut seen = std::collections::HashSet::new();
    for patch in &mut mesh.patches {
        let name = &patch.name;
        if name.is_empty()
            || !seen.insert(name.clone())
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return Err(invalid("Invalid or duplicate boundary name"));
        }
        let (kind, flow, pressure) = match patch.kind.as_str() {
            "empty" => ("empty", "empty", "empty"),
            "symmetry" | "symmetryPlane" => ("symmetryPlane", "symmetryPlane", "symmetryPlane"),
            "patch" | "wall" if name == inlet => ("patch", inlet_value.as_str(), "zeroGradient"),
            "patch" | "wall" if name == outlet => {
                ("patch", "zeroGradient", "fixedValue; value uniform 0")
            }
            "patch" | "wall" => ("wall", "noSlip", "zeroGradient"),
            _ => return Err(invalid("Unsupported boundary type")),
        };
        patch.kind = kind.into();
        patch.groups.clear();
        u.push_str(&format!("{name} {{ type {flow}; }}\n"));
        p.push_str(&format!("{name} {{ type {pressure}; }}\n"));
    }
    let mut settings = crate::channel::laminar_settings(nu);
    for (path, mut text) in [("0/U", u), ("0/p", p)] {
        text.push_str("}\n");
        settings.push(File { path, text });
    }
    std::fs::create_dir(dir).map_err(|e| CaseError::Io(format!("{}: {e}", dir.display())))?;
    files::write_raw(dir, &mesh)?;
    files::write_all(dir, &settings)?;
    Ok(Created {
        cells,
        points: mesh.points.len(),
        solid_cells: 0,
        application: "simpleFoam",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_core::{Aabb, Vec3};
    use vortia_mesh::{blocks, fluent, fluent_write};

    #[test]
    fn solve_reimported_box() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let out = dir.path().join("run");
        let raw = blocks::structured_box_raw(
            Aabb {
                min: Vec3::new(0.0, 0.0, 0.0),
                max: Vec3::new(2.0, 1.0, 1.0),
            },
            [4, 2, 2],
        )?;
        let msh = fluent_write::foam_to_fluent(&raw, &Default::default())?;
        let mesh = fluent::fluent_to_foam(&msh.text, Default::default())?;
        let create = |end: &str, nu| {
            create_from_mesh(&out, mesh.clone(), "xMin", end, [0.1, 0.0, 0.0], nu)
        };
        assert!(create("xMin", 0.01).is_err());
        assert!(create("missing", 0.01).is_err());
        assert!(create("xMax", f64::NAN).is_err());
        assert!(!out.exists());
        assert_eq!(create("xMax", 0.01)?.cells, 16);
        let control = out.join("system/controlDict");
        let settings = std::fs::read_to_string(&control)?;
        let short = settings.replace("2000;", "3;").replace("100;", "1;");
        std::fs::write(&control, &short)?;
        assert!(create("xMax", 0.02).is_err());
        assert_eq!(std::fs::read_to_string(control)?, short);
        let case = vortia_solvers::Case::open(&out)?;
        vortia_solvers::run(&case, |_| {})?;
        assert!(out.join("1/U").is_file());
        Ok(())
    }
}
