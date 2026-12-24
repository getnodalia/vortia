//! Reading a DXF as a flow region and saying, before any mesh is made, what was understood:
//! the size and unit, which layer became which kind of boundary, and what is missing.

use vortia_cad::dxf;

use crate::{Result, StudyError};

/// What a boundary does, from its layer's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Inlet,
    Outlet,
    Symmetry,
    Wall,
}

impl Role {
    pub fn of(name: &str) -> Self {
        match name {
            "inlet" => Role::Inlet,
            "outlet" | "exit" => Role::Outlet,
            "symmetry" => Role::Symmetry,
            _ => Role::Wall,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Role::Inlet => "inlet",
            Role::Outlet => "outlet",
            Role::Symmetry => "symmetry plane",
            Role::Wall => "wall",
        }
    }
}

/// One named boundary of the region.
#[derive(Debug, Clone, PartialEq)]
pub struct Boundary {
    pub name: String,
    pub role: Role,
    /// Total length of its edges, mm.
    pub length_mm: f64,
    pub edges: usize,
}

/// What a drawing is, as a flow region.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// Width and height of the region after `scale`, mm.
    pub extent_mm: (f64, f64),
    pub boundaries: Vec<Boundary>,
    /// What the reader did that matters: the unit it assumed, what it left out.
    pub notes: Vec<String>,
    /// What stops a study from being made, each with what to do.
    pub problems: Vec<String>,
}

impl Import {
    /// The report shown to the person: size, unit, boundaries, notes, problems.
    pub fn text(&self, scale: f64) -> String {
        let mut s = format!(
            "Region {:.1} × {:.1} mm ({:.3} × {:.3} m), scale {scale}\n",
            self.extent_mm.0,
            self.extent_mm.1,
            self.extent_mm.0 / 1000.0,
            self.extent_mm.1 / 1000.0
        );
        for b in &self.boundaries {
            s.push_str(&format!(
                "  {:<12} {:<15} {:>9.1} mm in {} edge(s)\n",
                b.name,
                b.role.word(),
                b.length_mm,
                b.edges
            ));
        }
        for n in &self.notes {
            s.push_str(&format!("  note: {n}\n"));
        }
        for p in &self.problems {
            s.push_str(&format!("  PROBLEM: {p}\n"));
        }
        s
    }
}

/// Reads a drawing's bytes as a region. A drawing that cannot be one is an error that says why;
/// one that can but is not ready for a study (no inlet, a doubtful size) comes back with
/// `problems` or `notes`.
pub fn inspect(bytes: &[u8], scale: f64) -> Result<Import> {
    let mut drawing = dxf::parse(bytes).map_err(|e| {
        StudyError(format!(
            "the file is not a DXF Vortia can read as a region: {e}. Save it as an ASCII DXF (R12 to 2018) with the region as closed lines, arcs or polylines"
        ))
    })?;
    drawing
        .scale(scale)
        .map_err(|e| StudyError(e.to_string()))?;
    let (lo, hi) = drawing.bounds().ok_or_else(|| {
        StudyError(
            "the drawing has no lines, arcs or polylines on a visible layer in model space".into(),
        )
    })?;
    let sketch = drawing.sketch().map_err(|e| {
        StudyError(format!(
            "the outline is not one closed region: {e}. The edges must join end to end with no gaps (within 0.01 mm) and must not cross"
        ))
    })?;
    let loops = sketch
        .loops(5.0)
        .map_err(|e| StudyError(format!("the outline cannot be followed: {e}")))?;
    let mut boundaries: Vec<Boundary> = Vec::new();
    for edge in loops.iter().flatten() {
        let length: f64 = edge
            .points
            .windows(2)
            .map(|w| match w {
                [p, q] => (q.0 - p.0).hypot(q.1 - p.1),
                _ => 0.0,
            })
            .sum();
        match boundaries.iter_mut().find(|b| b.name == edge.patch) {
            Some(b) => {
                b.length_mm += length;
                b.edges += 1;
            }
            None => boundaries.push(Boundary {
                name: edge.patch.clone(),
                role: Role::of(&edge.patch),
                length_mm: length,
                edges: 1,
            }),
        }
    }
    let width = hi.0 - lo.0;
    let height = hi.1 - lo.1;
    let mut notes = drawing.notes.clone();
    let mut problems = Vec::new();
    let layers: Vec<&str> = boundaries.iter().map(|b| b.name.as_str()).collect();
    let has = |r: Role| boundaries.iter().any(|b| b.role == r);
    if !has(Role::Inlet) {
        problems.push(format!(
            "no layer is called 'inlet' (layers found: {}). Put the edge where the air enters on a layer named inlet",
            layers.join(", ")
        ));
    }
    if !has(Role::Outlet) {
        problems.push(format!(
            "no layer is called 'outlet' (layers found: {}). Put the edge where the air leaves on a layer named outlet",
            layers.join(", ")
        ));
    }
    if width.max(height) < 1.0 {
        notes.push(format!(
            "the region is only {:.3} mm across: a drawing in metres needs scale=1000 (millimetres are assumed when the file has no unit)",
            width.max(height)
        ));
    } else if width.max(height) > 100_000.0 {
        notes.push(format!(
            "the region is {:.0} m across: a drawing in micrometres or with the wrong unit needs a smaller scale",
            width.max(height) / 1000.0
        ));
    }
    Ok(Import {
        extent_mm: (width, height),
        boundaries,
        notes,
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_is_read_as_an_outlet() {
        assert_eq!(Role::of("exit"), Role::Outlet);
        assert_eq!(Role::of("axis"), Role::Wall);
    }

    pub(crate) fn tunnel_dxf(layer_inlet: &str) -> String {
        let lines = [
            (layer_inlet, (0.0, 0.0), (0.0, 300.0)),
            ("wall", (0.0, 300.0), (600.0, 300.0)),
            ("wall", (600.0, 300.0), (1000.0, 150.0)),
            ("wall", (1000.0, 150.0), (1800.0, 150.0)),
            ("outlet", (1800.0, 150.0), (1800.0, 0.0)),
            ("symmetry", (1800.0, 0.0), (0.0, 0.0)),
        ];
        let mut out = String::from("0\nSECTION\n2\nENTITIES\n");
        for (layer, a, b) in lines {
            out.push_str(&format!(
                "0\nLINE\n8\n{layer}\n10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n",
                a.0, a.1, b.0, b.1
            ));
        }
        out.push_str("0\nENDSEC\n0\nEOF\n");
        out
    }

    #[test]
    fn a_tunnel_is_read_with_its_boundaries() {
        let r = inspect(tunnel_dxf("inlet").as_bytes(), 1.0).unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert_eq!(r.extent_mm, (1800.0, 300.0));
        let roles: Vec<_> = r.boundaries.iter().map(|b| b.role).collect();
        assert!(
            roles.contains(&Role::Inlet)
                && roles.contains(&Role::Outlet)
                && roles.contains(&Role::Symmetry)
        );
        let wall = r.boundaries.iter().find(|b| b.name == "wall").unwrap();
        assert!((wall.length_mm - (600.0 + 400f64.hypot(150.0) + 800.0)).abs() < 1e-6);
    }

    #[test]
    fn a_missing_inlet_is_explained_with_the_layers_found() {
        let r = inspect(tunnel_dxf("entrada").as_bytes(), 1.0).unwrap();
        assert_eq!(r.problems.len(), 1);
        assert!(r.problems[0].contains("inlet") && r.problems[0].contains("entrada"));
    }

    #[test]
    fn scale_and_unit_doubts_are_reported() {
        let small = inspect(tunnel_dxf("inlet").as_bytes(), 0.0001).unwrap();
        assert!(small.notes.iter().any(|n| n.contains("scale=1000")));
        assert!(inspect(tunnel_dxf("inlet").as_bytes(), 0.0).is_err());
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(inspect(b"not a dxf", 1.0).is_err());
        assert!(inspect(b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n", 1.0).is_err());
    }
}
