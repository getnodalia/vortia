// SPDX-License-Identifier: MIT OR Apache-2.0
//! The fluid between two cylinders about `z`, in two rings of cells.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use vortia_core::Vec3;
use vortia_mesh::blockmesh::block_mesh;
use vortia_mesh::{MeshGeometry, PolyMesh};

use super::{HEADER, edit, march, write};

pub const INNER: f64 = 0.5;
pub const EDGE: f64 = 0.7;
pub const OUTER: f64 = 1.0;
pub const NU: f64 = 0.02;
pub const TURN: f64 = 2.0;
pub const SPAN: f64 = 0.1;
pub const AROUND: usize = 16;
pub const ACROSS: usize = 12;

/// Two rings about `z`, the cells of the inner one in the zone `rotor`. The walls are the `rotor`
/// at `INNER` and the `vessel` at `OUTER`, both `oval` times longer along `x` than along `y`.
pub fn rings(dir: &Path, edge: f64, oval: f64) {
    draw(dir, &[INNER, edge, OUTER], oval);
}

/// The same with the rings apart along `EDGE`, where the sides `inside` and `outside` of a seam
/// are, for the inner one to slide.
pub fn sliding_rings(dir: &Path) {
    draw(dir, &[INNER, EDGE, EDGE, OUTER], 1.0);
}

fn draw(dir: &Path, radii: &[f64], oval: f64) {
    let (mut vertices, mut blocks, mut arcs) = (String::new(), String::new(), String::new());
    let (mut rotor, mut vessel, mut planes) = (String::new(), String::new(), String::new());
    for z in [0.0, SPAN] {
        for &r in radii {
            for q in 0..4 {
                let a = f64::from(q) * PI / 2.0;
                write!(vertices, "({} {} {z}) ", r * a.cos() * oval, r * a.sin()).unwrap();
            }
        }
    }
    let level = 4 * radii.len();
    let at = |z: usize, ring: usize, q: usize| z * level + ring * 4 + q % 4;
    let outer = radii.len() - 2;
    let (mut inside, mut outside) = (String::new(), String::new());
    for q in 0..4 {
        for (ring, zone) in [(0, "rotor"), (outer, "")] {
            let corners = |z| {
                format!(
                    "{} {} {} {}",
                    at(z, ring, q),
                    at(z, ring + 1, q),
                    at(z, ring + 1, q + 1),
                    at(z, ring, q + 1)
                )
            };
            writeln!(
                blocks,
                "hex ({} {}) {zone} ({ACROSS} {AROUND} 1) simpleGrading (1 1 1)",
                corners(0),
                corners(1)
            )
            .unwrap();
            write!(planes, "({}) ({}) ", corners(0), corners(1)).unwrap();
        }
        let a = (q as f64 + 0.5) * PI / 2.0;
        for (z, height) in [(0, 0.0), (1, SPAN)] {
            for (ring, r) in radii.iter().enumerate() {
                if oval == 1.0 {
                    let (x, y) = (r * a.cos(), r * a.sin());
                    let (from, to) = (at(z, ring, q), at(z, ring, q + 1));
                    writeln!(arcs, "arc {from} {to} ({x} {y} {height})").unwrap();
                }
            }
        }
        let side = |ring| {
            let (a, b) = (at(0, ring, q), at(0, ring, q + 1));
            format!("({a} {b} {} {}) ", b + level, a + level)
        };
        rotor += &side(0);
        vessel += &side(outer + 1);
        inside += &side(1);
        outside += &side(outer);
    }
    let seam = |name: &str, other: &str, faces: &str| {
        format!("{name} {{ type cyclicAMI; neighbourPatch {other}; faces ({faces}); }} ")
    };
    let mut seams = String::new();
    if outer == 2 {
        seams = seam("inside", "outside", &inside) + &seam("outside", "inside", &outside);
    }
    let dict = format!(
        "{HEADER}scale 1; vertices ({vertices}); blocks ({blocks}); edges ({arcs}); boundary ( \
         rotor {{ type wall; faces ({rotor}); }} vessel {{ type wall; faces ({vessel}); }} \
         planes {{ type empty; faces ({planes}); }} {seams});"
    );
    write(&dir.join("system/blockMeshDict"), &dict);
    let (_, dict) = vortia_foamfile::FoamFile::open(dir.join("system/blockMeshDict"))
        .unwrap()
        .dictionary()
        .unwrap();
    block_mesh(&dict).unwrap().write_case(dir).unwrap();
}

/// The case at rest, with this `U` on the two walls and this file of turning zones, if any.
pub fn case(dir: &Path, rotor: &str, vessel: &str, frames: Option<&str>) {
    let field = |name: &str, class: &str, dims: &str, value: &str, walls: [&str; 2]| {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class {class}; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {value};\n\
                 boundaryField {{ rotor {{ {} }} vessel {{ {} }} planes {{ type empty; }} \
                 \"(inside|outside)\" {{ type cyclicAMI; }} }}\n",
                walls[0], walls[1]
            ),
        );
    };
    field(
        "U",
        "volVectorField",
        "[0 1 -1 0 0 0 0]",
        "(0 0 0)",
        [rotor, vessel],
    );
    let free = "type zeroGradient;";
    field("p", "volScalarField", "[0 2 -2 0 0 0 0]", "0", [free, free]);
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application simpleFoam; startFrom latestTime; startTime 0; stopAt endTime; \
             endTime 2000; deltaT 1; writeControl timeStep; writeInterval 2000; \
             writeFormat ascii; writePrecision 12; functions {{ torque {{ type forces; \
             patches (rotor); rho rhoInf; rhoInf 1000; CofR (0 0 0); }} }}"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default steadyState; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) bounded Gauss linearUpwind grad(U); \
             div((nuEff*dev2(T(grad(U))))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear corrected; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default corrected; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ p {{ solver PCG; preconditioner DIC; tolerance 1e-12; \
             relTol 0.01; }} U {{ solver PBiCGStab; preconditioner DILU; tolerance 1e-12; \
             relTol 0.01; }} }} SIMPLE {{ consistent yes; pRefCell 0; pRefValue 0; \
             residualControl {{ p 1e-7; U 1e-8; }} }} relaxationFactors {{ equations {{ U 0.9; }} }}"
        ),
    );
    write(
        &dir.join("constant/transportProperties"),
        &format!("{HEADER}transportModel Newtonian; nu {NU};"),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;"),
    );
    if let Some(text) = frames {
        write(
            &dir.join("constant/MRFProperties"),
            &format!("{HEADER}{text}"),
        );
    }
}

/// The case made one of `pimpleFoam` from this velocity on, in `steps` steps up to `end`.
pub fn in_time(dir: &Path, end: f64, steps: usize, u: impl Fn(Vec3) -> Vec3) {
    march(dir, end, steps);
    let mesh = PolyMesh::read_case(dir).unwrap();
    let mut values = String::new();
    for c in MeshGeometry::compute(&mesh).cell_centres {
        let u = u(c);
        write!(values, "({} {} 0) ", u.x, u.y).unwrap();
    }
    let field = format!(
        "internalField nonuniform List<vector> {} ({values});",
        mesh.n_cells()
    );
    edit(dir, "0/U", &[("internalField uniform (0 0 0);", &field)]);
}

/// `v = A r + B / r` when the inner cylinder turns at `inner` rad/s and the outer one at `outer`.
pub fn exact(r: f64, inner: f64, outer: f64) -> f64 {
    let (a2, b2) = (INNER * INNER, OUTER * OUTER);
    let a = (outer * b2 - inner * a2) / (b2 - a2);
    a * r + (inner - outer) * a2 * b2 / (b2 - a2) / r
}

/// The Bessel functions of order one, from their integrals.
pub fn bessel(x: f64) -> (f64, f64) {
    let sum = |to: f64, f: &dyn Fn(f64) -> f64| {
        const N: usize = 4000;
        let h = to / N as f64;
        (0..N).map(|i| f((i as f64 + 0.5) * h) * h).sum::<f64>()
    };
    let j = sum(PI, &|t| (t - x * t.sin()).cos()) / PI;
    let y = sum(PI, &|t| (x * t.sin() - t).sin()) / PI
        - sum(12.0, &|t| 2.0 * t.sinh() * (-x * t.sinh()).exp()) / PI;
    (j, y)
}

/// A swirl between the two cylinders at rest that keeps its shape while it dies as `exp(-ν λ² t)`:
/// its `λ` and its velocity at a radius, 1 at most or so.
pub fn dying_swirl() -> (f64, impl Fn(f64) -> f64) {
    let at = |l: f64, r: f64| {
        let ((ja, ya), (j, y)) = (bessel(l * INNER), bessel(l * r));
        j * ya - y * ja
    };
    let (mut low, mut high) = (5.0, 8.0);
    assert!(at(low, OUTER) * at(high, OUTER) < 0.0);
    for _ in 0..50 {
        let middle = 0.5 * (low + high);
        if at(low, OUTER) * at(middle, OUTER) > 0.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    let most = at(low, 0.5 * (INNER + OUTER));
    (low, move |r| at(low, r) / most)
}

/// One eddy to a side, that goes round as it dies.
pub fn eddy(c: Vec3) -> Vec3 {
    let (r, a) = (c.x.hypot(c.y), c.y.atan2(c.x));
    let s = PI * (r - INNER) / (OUTER - INNER);
    let (out, along) = (
        -0.06 * a.sin() * s.sin().powi(2) / r,
        -0.06 * a.cos() * (2.0 * s).sin() * PI / (OUTER - INNER) + 0.6 * s.sin().powi(2),
    );
    Vec3::new(
        out * a.cos() - along * a.sin(),
        out * a.sin() + along * a.cos(),
        0.0,
    )
}

/// The file of a zone that turns, with these walls in it standing still.
pub fn turning(zone: &str, omega: f64, fixed: &str) -> String {
    format!(
        "MRF1 {{ cellZone {zone}; active yes; nonRotatingPatches ({fixed}); origin (0 0 0); \
         axis (0 0 1); omega {omega}; }}"
    )
}

/// The last torque on the inner wall.
pub fn last_torque(dir: &Path) -> f64 {
    let text = std::fs::read_to_string(dir.join("postProcessing/torque/0/moment.dat")).unwrap();
    let last = text.lines().last().unwrap();
    last.split('\t').nth(3).unwrap().parse().unwrap()
}
