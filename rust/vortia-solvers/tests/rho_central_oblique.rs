//! The engine's central-upwind solver against the oblique shock relations (the θ-β-M relation and
//! the Rankine-Hugoniot jumps; Anderson, *Modern Compressible Flow*, ch. 4): Mach 2 air turned
//! through 10° by a wedge that starts at the inlet. The flow behind the attached shock is uniform,
//! so its pressure, density and Mach number, and the angle of the shock, are known in closed form.
//!
//! The wall is `U = 0` with no viscosity (`mu 0`): its mass flux is zero and its momentum flux is
//! the pressure alone, which is what an inviscid slip wall does. The tolerances were fixed before
//! the first run, except the three jumps, which came out within 0.3 % and were then held to 1 %.

use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_solvers::{Case, rho_central};

mod common;

use common::{rho_central_dictionaries, write};

const GAMMA: f64 = 1.4;
const R_GAS: f64 = 8314.46261815324 / 28.96;
const MACH: f64 = 2.0;
const TURN_DEGREES: f64 = 10.0;
const P1: f64 = 1.0e5;
const T1: f64 = 300.0;
const LENGTH: f64 = 1.0;
const HEIGHT: f64 = 1.2;
const NX: usize = 80;
const NY: usize = 48;
const STEP: f64 = 4.0e-6;
/// About three flow-through times of the domain.
const END: f64 = 4.0e-3;

/// The shock angle of the weak solution of `tan θ = 2 cot β (M² sin²β − 1) / (M² (γ + cos 2β) + 2)`
/// by bisection between the Mach angle and the angle of the strongest shock.
fn shock_angle(m: f64, theta: f64) -> f64 {
    let f = |beta: f64| {
        2.0 / beta.tan() * (m * m * beta.sin().powi(2) - 1.0)
            / (m * m * (GAMMA + (2.0 * beta).cos()) + 2.0)
            - theta.tan()
    };
    // The deflection grows from zero at the Mach angle to its maximum, then falls back to zero at
    // 90°: the weak solution is the first root, below the maximum.
    let mut lo = (1.0 / m).asin() + 1e-9;
    let mut best = (lo, f64::MIN);
    for k in 0..2000 {
        let b = lo + (std::f64::consts::FRAC_PI_2 - lo) * f64::from(k) / 2000.0;
        let v = f(b);
        if v > best.1 {
            best = (b, v);
        }
    }
    let mut hi = best.0;
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Pressure ratio, density ratio and Mach number behind the shock.
fn jumps(m: f64, beta: f64, theta: f64) -> (f64, f64, f64) {
    let mn2 = (m * beta.sin()).powi(2);
    let p = 1.0 + 2.0 * GAMMA / (GAMMA + 1.0) * (mn2 - 1.0);
    let rho = (GAMMA + 1.0) * mn2 / ((GAMMA - 1.0) * mn2 + 2.0);
    let mn2_after = ((GAMMA - 1.0) * mn2 + 2.0) / (2.0 * GAMMA * mn2 - (GAMMA - 1.0));
    (p, rho, (mn2_after.sqrt()) / (beta - theta).sin())
}

#[test]
fn the_relations_reproduce_the_textbook_values() {
    // Anderson's table for M = 2, θ = 10°: β = 39.31°, p2/p1 = 1.707, ρ2/ρ1 = 1.458, M2 = 1.641.
    let theta = TURN_DEGREES.to_radians();
    let beta = shock_angle(MACH, theta);
    assert!(
        (beta.to_degrees() - 39.31).abs() < 0.01,
        "{}",
        beta.to_degrees()
    );
    let (p, rho, m2) = jumps(MACH, beta, theta);
    assert!((p - 1.707).abs() < 1e-3, "{p}");
    assert!((rho - 1.458).abs() < 1e-3, "{rho}");
    assert!((m2 - 1.641).abs() < 1e-3, "{m2}");
}

/// The wedge's mesh, its fields and its dictionaries; the cell centres in the solver's order.
fn wedge(dir: &Path) -> Vec<Vec3> {
    let bounds = vortia_core::Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(LENGTH, 1.0, 0.02),
    };
    let mut raw = structured_box_raw(bounds, [NX, NY, 1]).unwrap();
    // The bottom follows the ramp, the top stays flat.
    let slope = TURN_DEGREES.to_radians().tan();
    for p in &mut raw.points {
        let wall = slope * p.x;
        p.y = wall + p.y * (HEIGHT - wall);
    }
    let p = raw.patches.clone();
    let part = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![kind.into()],
        dict: Default::default(),
    };
    // xMin, xMax, yMin, yMax | zMin, zMax
    raw.patches = vec![
        part("inlet", "patch", &p[0..1]),
        part("outlet", "patch", &p[1..2]),
        part("wall", "wall", &p[2..3]),
        part("top", "patch", &p[3..4]),
        part("sides", "empty", &p[4..6]),
    ];
    raw.write_case(dir).unwrap();
    let centres = MeshGeometry::compute(&PolyMesh::from_raw(raw).unwrap()).cell_centres;

    let speed = MACH * (GAMMA * R_GAS * T1).sqrt();
    let boundaries = |p: &str, t: &str, u: &str| -> [String; 3] {
        let free = |name: &str, free: &str| {
            format!(
                "boundaryField {{ inlet {{ type fixedValue; value uniform {free}; }} \
                 outlet {{ type zeroGradient; }} wall {{ type {}; {} }} \
                 top {{ type fixedValue; value uniform {free}; }} sides {{ type empty; }} }}",
                if name == "U" {
                    "fixedValue"
                } else {
                    "zeroGradient"
                },
                if name == "U" {
                    "value uniform (0 0 0);"
                } else {
                    ""
                }
            )
        };
        [free("p", p), free("T", t), free("U", u)]
    };
    let [bp, bt, bu] = boundaries(&P1.to_string(), &T1.to_string(), &format!("({speed} 0 0)"));
    for (name, dims, class, internal, boundary) in [
        ("p", "[1 -1 -2 0 0 0 0]", "Scalar", P1.to_string(), bp),
        ("T", "[0 0 0 1 0 0 0]", "Scalar", T1.to_string(), bt),
        (
            "U",
            "[0 1 -1 0 0 0 0]",
            "Vector",
            format!("({speed} 0 0)"),
            bu,
        ),
    ] {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class vol{class}Field; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {internal};\n{boundary}\n"
            ),
        );
    }
    rho_central_dictionaries(dir, END, STEP);
    centres
}

#[test]
fn a_wedge_in_mach_two_flow_makes_the_oblique_shock_of_theory() {
    let theta = TURN_DEGREES.to_radians();
    let beta = shock_angle(MACH, theta);
    let (p_ratio, rho_ratio, m2) = jumps(MACH, beta, theta);

    let dir = tempfile::tempdir().unwrap();
    let centres = wedge(dir.path());
    let case = Case::open(dir.path()).unwrap();
    let steps = rho_central::run(&case, |_| {}).unwrap();
    assert_eq!(steps.len(), (END / STEP).round() as usize);

    let time = format!("{END}");
    let read = |name: &str| {
        ScalarField::read(dir.path().join(&time).join(name))
            .unwrap()
            .internal
            .expand(NX * NY)
            .unwrap()
    };
    let (p, t, rho) = (read("p"), read("T"), read("rho"));
    let u = VectorField::read(dir.path().join(&time).join("U"))
        .unwrap()
        .internal
        .expand(NX * NY)
        .unwrap();
    let rho1 = P1 / (R_GAS * T1);

    // A column at three quarters of the length: the wall at 0.132, the shock at 0.614.
    let i = (0.75 * NX as f64) as usize;
    let column = |j: usize| i + NX * j;
    let x = centres[column(0)].x;
    let shock_y = x * beta.tan();

    // Away from both the wall and the shock the flow is the uniform flow behind the shock.
    let wall_y = x * theta.tan();
    let inside: Vec<usize> = (0..NY)
        .filter(|&j| {
            let y = centres[column(j)].y;
            y > wall_y + 0.1 && y < shock_y - 0.1
        })
        .collect();
    assert!(
        inside.len() >= 5,
        "{} cells between the wall and the shock",
        inside.len()
    );
    for &j in &inside {
        let c = column(j);
        let mach = u[c].x.hypot(u[c].y) / (GAMMA * R_GAS * t[c]).sqrt();
        let near = |got: f64, want: f64, tol: f64, what: &str| {
            assert!(
                (got - want).abs() / want < tol,
                "{what} at y = {:.3}: {got} against {want}",
                centres[c].y
            );
        };
        near(p[c] / P1, p_ratio, 0.01, "p2/p1");
        near(rho[c] / rho1, rho_ratio, 0.01, "rho2/rho1");
        near(mach, m2, 0.01, "M2");
        // The flow is parallel to the wall.
        let angle = u[c].y.atan2(u[c].x);
        assert!(
            (angle - theta).abs() < 0.005,
            "flow angle {angle} against {theta}"
        );
    }

    // The shock is where the pressure crosses the middle of the jump, coming down the column.
    let middle = P1 * (1.0 + p_ratio) / 2.0;
    let mut found = None;
    for j in (1..NY).rev() {
        let (above, below) = (p[column(j)], p[column(j - 1)]);
        if above < middle && below >= middle {
            let (ya, yb) = (centres[column(j)].y, centres[column(j - 1)].y);
            found = Some(ya + (yb - ya) * (middle - above) / (below - above));
            break;
        }
    }
    let found = found.expect("no shock in the column");
    let cell = HEIGHT / NY as f64;
    assert!(
        (found - shock_y).abs() < 2.0 * cell,
        "the shock is at y = {found}, theory {shock_y} ({cell} per cell)"
    );

    // Above the shock the flow is undisturbed.
    let top = column(NY - 1);
    assert!(
        (p[top] - P1).abs() / P1 < 1e-3,
        "p above the shock {}",
        p[top]
    );
}
