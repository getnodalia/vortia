//! The k-ω SST model marched by `vortiaCentralFoam`, against the decay of turbulence in a uniform
//! stream: with no shear and no wall there is nothing but destruction, so along the stream
//! `dω/dx = −β ω²/U` and `dk/dx = −β* k ω/U`, whose solution is
//! `ω = ω0/(1 + β ω0 x/U)` and `k = k0 (1 + β ω0 x/U)^(−β*/β)`, with the outer constants of the
//! model (β = 0.0828, β* = 0.09; Menter 1994). The tolerances were fixed before the first run.

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::ScalarField;
use vortia_mesh::blocks::structured_box_raw;
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_solvers::{Case, rho_central};

mod common;

use common::{HEADER, rho_central_dictionaries, write};

const SPEED: f64 = 700.0;
const K0: f64 = 100.0;
const OMEGA0: f64 = 2.0e4;
const BETA: f64 = 0.0828;
const BETA_STAR: f64 = 0.09;
const R_GAS: f64 = 8314.46261815324 / 28.96;
const ITERATIONS: usize = 200;

/// Writes a straight 5 degree slice of a ring, one cell high and with no wall, holding a uniform
/// supersonic stream along x.
fn stream(dir: &Path, cells: usize, k0: f64) -> Vec<Vec3> {
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(1.0, 1.0, 1.0),
    };
    let mut raw = structured_box_raw(bounds, [cells, 1, 1]).unwrap();
    for p in &mut raw.points {
        let r = 0.5 + 0.1 * p.y;
        let side = if p.z > 0.5 { 1.0 } else { -1.0 };
        (p.y, p.z) = (r, side * r * 2.5_f64.to_radians().tan());
    }
    for (patch, (name, kind)) in raw.patches.iter_mut().zip([
        ("inlet", "patch"),
        ("outlet", "patch"),
        ("inner", "patch"),
        ("outer", "patch"),
        ("front", "wedge"),
        ("back", "wedge"),
    ]) {
        (patch.name, patch.kind) = (name.into(), kind.into());
        patch.groups = vec![kind.into()];
    }
    raw.write_case(dir).unwrap();
    let centres = MeshGeometry::compute(&PolyMesh::from_raw(raw).unwrap()).cell_centres;

    let speed = format!("({SPEED} 0 0)");
    let fixed = |v: &str| format!("type fixedValue; value uniform {v};");
    let free = "type zeroGradient;".to_string();
    let made = "type calculated; value uniform 0;".to_string();
    for (name, dims, class, value, inlet, open) in [
        (
            "p",
            "[1 -1 -2 0 0 0 0]",
            "Scalar",
            "1e5".to_string(),
            fixed("1e5"),
            free.clone(),
        ),
        (
            "T",
            "[0 0 0 1 0 0 0]",
            "Scalar",
            "300".into(),
            fixed("300"),
            free.clone(),
        ),
        (
            "U",
            "[0 1 -1 0 0 0 0]",
            "Vector",
            speed.clone(),
            fixed(&speed),
            free.clone(),
        ),
        (
            "k",
            "[0 2 -2 0 0 0 0]",
            "Scalar",
            k0.to_string(),
            fixed(&k0.to_string()),
            free.clone(),
        ),
        (
            "omega",
            "[0 0 -1 0 0 0 0]",
            "Scalar",
            OMEGA0.to_string(),
            fixed(&OMEGA0.to_string()),
            free.clone(),
        ),
        (
            "nut",
            "[0 2 -1 0 0 0 0]",
            "Scalar",
            "0".into(),
            made.clone(),
            made.clone(),
        ),
        (
            "alphat",
            "[1 -1 -1 0 0 0 0]",
            "Scalar",
            "0".into(),
            made.clone(),
            made.clone(),
        ),
    ] {
        let side = if name == "U" { "type slip;" } else { &open };
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class vol{class}Field; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {value};\n\
                 boundaryField {{ inlet {{ {inlet} }} outlet {{ {open} }} \
                 inner {{ {side} }} outer {{ {side} }} \
                 front {{ type wedge; }} back {{ type wedge; }} }}\n"
            ),
        );
    }
    rho_central_dictionaries(dir, 1.0, 1.0);
    replace(
        dir,
        "constant/thermophysicalProperties",
        "mu 0",
        "mu 1.8e-5",
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        "FoamFile { version 2.0; format ascii; class dictionary; object turbulenceProperties; }\n\
         simulationType RAS; RAS { RASModel kOmegaSST; turbulence on; }\n",
    );
    centres
}

fn replace(dir: &Path, name: &str, from: &str, to: &str) {
    let path = dir.join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{name} has no '{from}': {text}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// Marches the stream to its steady state: the largest relative errors of k and ω.
fn errors(cells: usize, k0: f64, effects: &str, exact: impl Fn(f64) -> (f64, f64)) -> (f64, f64) {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let centres = stream(dir, cells, k0);
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
             endTime {ITERATIONS}; deltaT 1; writeControl timeStep; writeInterval {ITERATIONS}; \
             writePrecision 17; maxCo 5; implicit yes; maxDiffusionCo 5; maxDeltaT 1; \
             rDeltaTSmoothingCoeff 0.5; noSwirl true;"
        ),
    );
    replace(
        dir,
        "system/fvSchemes",
        "default Euler",
        "default localEuler",
    );
    replace(
        dir,
        "system/fvSchemes",
        "divSchemes { default none; }",
        "divSchemes { default none; div(tauMC) Gauss linear; \
         div(phi,k) bounded Gauss upwind; div(phi,omega) bounded Gauss upwind; } \
         wallDist { method meshWave; }",
    );
    replace(
        dir,
        "system/fvSolution",
        "solvers {",
        "solvers { \"(U|e|k|omega)\" { solver smoothSolver; smoother symGaussSeidel; \
         tolerance 1e-12; relTol 0; }",
    );
    replace(
        dir,
        "constant/turbulenceProperties",
        "turbulence on;",
        &format!("turbulence on; kOmegaSSTCoeffs {{ compressibilityEffects {effects}; }}"),
    );
    let case = Case::open(dir).unwrap();
    rho_central::run_vortia(&case, |_| {}).unwrap();

    let read = |name: &str| {
        ScalarField::read(dir.join(ITERATIONS.to_string()).join(name))
            .unwrap()
            .internal
            .expand(cells)
            .unwrap()
    };
    let (k, omega) = (read("k"), read("omega"));
    let mut worst = (0.0_f64, 0.0_f64);
    for (c, (k, omega)) in centres.iter().zip(k.iter().zip(&omega)) {
        let (want_k, want_omega) = exact(c.x);
        worst.0 = worst.0.max((k - want_k).abs() / want_k);
        worst.1 = worst.1.max((omega - want_omega).abs() / want_omega);
    }
    worst
}

/// The march ends on the exact decay, and twice the cells halve what is left, as the first-order
/// convection of the model should.
#[test]
fn turbulence_decays_along_a_uniform_stream_as_the_model_says() {
    let exact = |x: f64| {
        let decay = 1.0 + BETA * OMEGA0 * x / SPEED;
        (K0 * decay.powf(-BETA_STAR / BETA), OMEGA0 / decay)
    };
    let (coarse, fine) = (
        errors(50, K0, "none", exact),
        errors(100, K0, "none", exact),
    );
    eprintln!("50 cells: k {:.5}, omega {:.5}", coarse.0, coarse.1);
    eprintln!("100 cells: k {:.5}, omega {:.5}", fine.0, fine.1);
    assert!(coarse.0 < 0.03 && coarse.1 < 0.03, "{coarse:?}");
    assert!(
        fine.0 < 0.6 * coarse.0 && fine.1 < 0.6 * coarse.1,
        "{coarse:?} {fine:?}"
    );
}

/// With a correction for compressibility a strong turbulence (Mt = 0.41 at the inlet) dies
/// sooner, as the model's two equations integrated along the stream say. `extra` is the share by
/// which `Mt²` raises the destruction of k and lowers that of ω.
fn compressible(effects: &str, extra: impl Fn(f64) -> f64) {
    let k0 = 1.0e4;
    let sound_squared = 1004.5 / (1004.5 - R_GAS) * R_GAS * 300.0;
    let slope = |[k, omega]: [f64; 2]| {
        let extra = extra(2.0 * k / sound_squared);
        [
            -BETA_STAR * (1.0 + extra) * k * omega / SPEED,
            -(BETA - BETA_STAR * extra) * omega * omega / SPEED,
        ]
    };
    // Midpoint rule with steps far below the mesh's.
    let exact = |x: f64| {
        let steps = 2000;
        let h = x / f64::from(steps);
        let [k, omega] = (0..steps).fold([k0, OMEGA0], |y, _| {
            let a = slope(y);
            let b = slope([y[0] + 0.5 * h * a[0], y[1] + 0.5 * h * a[1]]);
            [y[0] + h * b[0], y[1] + h * b[1]]
        });
        (k, omega)
    };
    let plain = k0 * (1.0 + BETA * OMEGA0 / SPEED).powf(-BETA_STAR / BETA);
    let end = exact(1.0).0;
    let error = errors(100, k0, effects, exact);
    eprintln!("{effects}: k at the end {end:.0}, without the effects {plain:.0}");
    eprintln!("100 cells: k {:.5}, omega {:.5}", error.0, error.1);
    assert!(
        plain > 1.09 * end,
        "the correction does not show: {plain} {end}"
    );
    assert!(error.0 < 0.03 && error.1 < 0.03, "{error:?}");
}

#[test]
fn wilcox_compressibility_shortens_the_life_of_the_turbulence() {
    compressible("Wilcox", |mt2| 1.5 * (mt2 - 0.0625).max(0.0));
}

/// Without shear the pressure dilatation only gives back a fifth of the dissipation.
#[test]
fn suzen_hoffmann_compressibility_shortens_the_life_of_the_turbulence() {
    compressible("SuzenHoffmann", |mt2| (1.0 - 0.2) * mt2);
}

/// `rhoCentralFoam` has not been checked with the model, and says where to run it.
#[test]
fn rho_central_foam_refuses_the_model() {
    let dir = tempfile::tempdir().unwrap();
    stream(dir.path(), 4, K0);
    let case = Case::open(dir.path()).unwrap();
    let error = rho_central::run(&case, |_| {}).unwrap_err().to_string();
    assert!(error.contains("use vortiaCentralFoam"), "{error}");
}
