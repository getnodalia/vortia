// SPDX-License-Identifier: MIT OR Apache-2.0
//! Zones that turn with a rotor (`constant/MRFProperties`).
//!
//! Between two cylinders about one axis there is a closed form to compare with, and the flow does
//! not care where the zone that turns ends.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::VectorField;
use vortia_mesh::blockmesh::block_mesh;
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_post::ForceReference;
use vortia_solvers::{Case, simple};

mod common;

use common::{HEADER, write};

const INNER: f64 = 0.5;
const EDGE: f64 = 0.7;
const OUTER: f64 = 1.0;
const NU: f64 = 0.02;
const TURN: f64 = 2.0;
const SPAN: f64 = 0.1;
const AROUND: usize = 16;
const ACROSS: usize = 12;

/// Two rings about `z`, the cells of the inner one in the zone `rotor`. The walls are the `rotor`
/// at `INNER` and the `vessel` at `OUTER`, both `oval` times longer along `x` than along `y`.
fn rings(dir: &Path, edge: f64, oval: f64) {
    let (mut vertices, mut blocks, mut arcs) = (String::new(), String::new(), String::new());
    let (mut rotor, mut vessel, mut planes) = (String::new(), String::new(), String::new());
    let radii = [INNER, edge, OUTER];
    for z in [0.0, SPAN] {
        for r in radii {
            for q in 0..4 {
                let a = f64::from(q) * PI / 2.0;
                write!(vertices, "({} {} {z}) ", r * a.cos() * oval, r * a.sin()).unwrap();
            }
        }
    }
    let at = |z: usize, ring: usize, q: usize| z * 12 + ring * 4 + q % 4;
    for q in 0..4 {
        for (ring, zone) in [(0, "rotor"), (1, "")] {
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
            format!("({a} {b} {} {}) ", b + 12, a + 12)
        };
        rotor += &side(0);
        vessel += &side(2);
    }
    let dict = format!(
        "{HEADER}scale 1; vertices ({vertices}); blocks ({blocks}); edges ({arcs}); boundary ( \
         rotor {{ type wall; faces ({rotor}); }} vessel {{ type wall; faces ({vessel}); }} \
         planes {{ type empty; faces ({planes}); }} );"
    );
    write(&dir.join("system/blockMeshDict"), &dict);
    let (_, dict) = vortia_foamfile::FoamFile::open(dir.join("system/blockMeshDict"))
        .unwrap()
        .dictionary()
        .unwrap();
    block_mesh(&dict).unwrap().write_case(dir).unwrap();
}

/// The case at rest, with this `U` on the two walls and this file of turning zones, if any.
fn case(dir: &Path, rotor: &str, vessel: &str, frames: Option<&str>) {
    let field = |name: &str, class: &str, dims: &str, value: &str, walls: [&str; 2]| {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class {class}; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {value};\n\
                 boundaryField {{ rotor {{ {} }} vessel {{ {} }} planes {{ type empty; }} }}\n",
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
             endTime 3000; deltaT 1; writeControl timeStep; writeInterval 3000; \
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

fn turning(zone: &str, omega: f64, fixed: &str) -> String {
    format!(
        "MRF1 {{ cellZone {zone}; active yes; nonRotatingPatches ({fixed}); origin (0 0 0); \
         axis (0 0 1); omega {omega}; }}"
    )
}

/// The velocity along the circles about the axis, by radius, and the last torque on the rotor.
fn solve(dir: &Path) -> (Vec<(f64, f64)>, f64, String) {
    let steps = simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    assert!(steps.len() < 3000, "it did not converge");
    let time = &steps.last().unwrap().time;
    let mesh = PolyMesh::read_case(dir).unwrap();
    let centres = MeshGeometry::compute(&mesh).cell_centres;
    let u = VectorField::read(dir.join(time).join("U")).unwrap();
    let u = u.internal.expand(mesh.n_cells()).unwrap();
    let out = (centres.iter().zip(&u))
        .map(|(c, u)| {
            let r = c.x.hypot(c.y);
            (r, (c.x * u.y - c.y * u.x) / r)
        })
        .collect();
    let text = std::fs::read_to_string(dir.join("postProcessing/torque/0/moment.dat")).unwrap();
    let last = text.lines().last().unwrap();
    let torque = last.split('\t').nth(3).unwrap().parse().unwrap();
    (out, torque, time.clone())
}

/// `v = A r + B / r` when the inner cylinder turns at `inner` rad/s and the outer one at `outer`.
fn exact(r: f64, inner: f64, outer: f64) -> f64 {
    let (a2, b2) = (INNER * INNER, OUTER * OUTER);
    let a = (outer * b2 - inner * a2) / (b2 - a2);
    a * r + (inner - outer) * a2 * b2 / (b2 - a2) / r
}

fn compare(flow: &[(f64, f64)], inner: f64, outer: f64, within: f64) {
    let fastest = TURN * INNER;
    for &(r, v) in flow {
        let known = exact(r, inner, outer);
        assert!(
            (v - known).abs() < within * fastest,
            "v({r}) = {v}, not {known}"
        );
    }
}

/// The torque a fluid between two cylinders takes to turn one of them, `4 π μ Ω a² b² / (b² - a²)`
/// per metre.
fn exact_torque() -> f64 {
    let (a2, b2) = (INNER * INNER, OUTER * OUTER);
    4.0 * PI * 1000.0 * NU * TURN * a2 * b2 / (b2 - a2) * SPAN
}

#[test]
fn a_shaft_turning_in_a_cup_gives_the_exact_flow_and_torque() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    rings(dir, EDGE, 1.0);
    let still = "type noSlip;";
    case(dir, still, still, Some(&turning("rotor", TURN, "")));
    let (flow, torque, end) = solve(dir);
    compare(&flow, TURN, 0.0, 5e-3);
    let known = -exact_torque();
    assert!((torque / known - 1.0).abs() < 0.02, "{torque}, not {known}");

    // Who reads the results finds the wall turning, and the same torque.
    let reference = ForceReference::default();
    let read = vortia_post::Case::open(dir).unwrap();
    let forces = read.forces(&end, &["rotor".to_owned()], &reference);
    let read = forces.unwrap();
    let read = (read.pressure_moment + read.viscous_moment).z * 1000.0;
    assert!((read / torque - 1.0).abs() < 1e-6, "{read}, not {torque}");
    let u = VectorField::read(dir.join(end).join("U"));
    let mesh = PolyMesh::read_case(dir).unwrap();
    let u = u.unwrap();
    let wall = u.patch_field(mesh.patches().first().unwrap()).unwrap();
    assert_eq!(wall.kind, "fixedValue");
    let v: Vec<Vec3> = wall.value.as_ref().unwrap().expand(4 * AROUND).unwrap();
    assert!(
        v.iter()
            .all(|v| (v.norm() / (TURN * INNER) - 1.0).abs() < 2e-3)
    );
}

/// The zone may end anywhere, or be the whole of the fluid, with a wall in it that stands still, or
/// not be there: the wall can be given its velocity instead.
#[test]
fn where_the_turning_zone_ends_does_not_matter() {
    let still = "type noSlip;";
    let run = |zone: Option<String>, edge: f64, rotor: &str| {
        let dir = tempfile::tempdir().unwrap();
        rings(dir.path(), edge, 1.0);
        case(dir.path(), rotor, still, zone.as_deref());
        solve(dir.path())
    };
    let (part, torque, _) = run(Some(turning("rotor", TURN, "")), EDGE, still);
    let (all, of_all, _) = run(Some(turning("all", TURN, "vessel")), EDGE, still);
    let mut values = String::new();
    let dir = tempfile::tempdir().unwrap();
    rings(dir.path(), EDGE, 1.0);
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    for f in mesh.patches().first().unwrap().faces() {
        let c = geo.face_centres[f];
        write!(values, "({} {} 0) ", -TURN * c.y, TURN * c.x).unwrap();
    }
    let wall = format!(
        "type fixedValue; value nonuniform List<vector> {} ({values});",
        4 * AROUND
    );
    let (none, ..) = run(None, EDGE, &wall);
    assert!(
        (of_all / torque - 1.0).abs() < 2e-3,
        "{of_all} and {torque}"
    );
    for other in [all, none] {
        for (a, b) in part.iter().zip(&other) {
            assert!(
                (a.1 - b.1).abs() < 2e-3 * TURN * INNER,
                "at {}: {} {}",
                a.0,
                a.1,
                b.1
            );
        }
    }
}

/// Fluid and walls that all turn together have no friction, however the frame is told.
#[test]
fn a_cup_that_turns_with_all_that_is_in_it_turns_as_a_solid() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    rings(dir, EDGE, 1.0);
    let still = "type noSlip;";
    let frame = turning("all", TURN, "").replace("omega 2", "omega constant 2");
    case(dir, still, still, Some(&frame));
    let (flow, torque, _) = solve(dir);
    compare(&flow, TURN, TURN, 2e-3);
    assert!(torque.abs() < 2e-3 * exact_torque(), "{torque}");
}

#[test]
fn a_zone_that_cannot_turn_is_refused() {
    let still = "type noSlip;";
    let refused = |frames: &str, oval: f64, rotor: &str| {
        let dir = tempfile::tempdir().unwrap();
        rings(dir.path(), EDGE, oval);
        case(dir.path(), rotor, still, Some(frames));
        let case = Case::open(dir.path()).unwrap();
        simple::run(&case, |_| {}).unwrap_err().to_string()
    };
    let good = turning("rotor", TURN, "");
    for (frames, oval, says) in [
        (turning("stator", TURN, ""), 1.0, "no cell zone 'stator'"),
        (turning("rotor", TURN, "bottom"), 1.0, "no patch 'bottom'"),
        (good.replace("(0 0 1)", "(0 0 0)"), 1.0, "axis"),
        (good.replace("origin (0 0 0)", "origin 0"), 1.0, "origin"),
        (
            good.replace("omega 2", "omega table ((0 0) (1 2))"),
            1.0,
            "omega",
        ),
        (good.replace("cellZone rotor;", ""), 1.0, "cellZone"),
        (good.clone(), 1.6, "not round"),
        (turning("all", TURN, "vessel"), 1.6, "not round"),
        (
            format!("{good} {}", good.replace("MRF1", "MRF2")),
            1.0,
            "some of its cells",
        ),
    ] {
        let err = refused(&frames, oval, still);
        assert!(err.contains(says), "{err}");
    }
    let err = refused(&good, 1.0, "type zeroGradient;");
    assert!(err.contains("noSlip or fixedValue"), "{err}");
}
