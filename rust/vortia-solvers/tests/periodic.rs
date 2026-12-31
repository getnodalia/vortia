// SPDX-License-Identifier: MIT OR Apache-2.0
//! Periodic sides and the force that keeps a flow going between them.
//!
//! Where a periodic flow is cut must not matter. The same flow on the same cells, cut open at two
//! different places, has to give the same numbers cell by cell; the cells here are uneven, so
//! that every correction of the schemes has something to correct at the cut. Between plane walls
//! there is a closed form to compare with.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::{Entry, Value};
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, ico, pimple, simple};

mod common;

use common::{HEADER, write};

const N: usize = 12;
const SIDE: f64 = 2.0 * PI;

/// The square of `N`×`N` cells whose left and right are a period apart, and whose bottom and top
/// are too unless they are `walls`. Its points are moved off the grid by a pattern that repeats;
/// `cut` is how many cells to the right of the pattern's start the square begins.
fn uneven_mesh(dir: &Path, cut: usize, walls: bool) {
    let h = SIDE / N as f64;
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(SIDE, SIDE, h),
    };
    let mut raw = structured_box_raw(bounds, [N, N, 1]).unwrap();
    for (n, p) in raw.points.iter_mut().enumerate() {
        let (i, j) = (n % (N + 1), n / (N + 1) % (N + 1));
        // Any pattern will do as long as it is not a smooth one.
        let (a, b) = (((i + cut) % N) as f64, (j % N) as f64);
        p.x += 0.18 * h * (2.3 * a + 1.7 * b).sin();
        if !walls || (1..N).contains(&j) {
            p.y += 0.18 * h * (3.1 * a - 1.1 * b).cos();
        }
    }
    let names = ["left", "right", "bottom", "top", "back", "front"];
    for (i, (patch, name)) in raw.patches.iter_mut().zip(names).enumerate() {
        patch.name = name.into();
        patch.groups = vec![];
        let twin = match i {
            0 => Some("right"),
            1 => Some("left"),
            2 if !walls => Some("top"),
            3 if !walls => Some("bottom"),
            _ => None,
        };
        patch.kind = match (i, twin) {
            (_, Some(_)) => "cyclic",
            (4.., _) => "empty",
            _ => "wall",
        }
        .into();
        if let Some(twin) = twin {
            patch.dict.insert(
                "neighbourPatch",
                Entry::Values(vec![Value::Word(twin.into())]),
            );
        }
    }
    raw.write_case(dir).unwrap();
}

/// The conditions of a field: `wall` on the walls, if the mesh has them.
fn conditions(wall: Option<&str>) -> String {
    let sides = wall.unwrap_or("type cyclic;");
    format!(
        "boundaryField {{ left {{ type cyclic; }} right {{ type cyclic; }} \
         bottom {{ {sides} }} top {{ {sides} }} \
         back {{ type empty; }} front {{ type empty; }} }}\n"
    )
}

fn scalar(dir: &Path, name: &str, dims: &str, value: &str, wall: Option<&str>) {
    write(
        &dir.join("0").join(name),
        &format!(
            "FoamFile {{ version 2.0; format ascii; class volScalarField; object {name}; }}\n\
             dimensions {dims}; internalField {value};\n{}",
            conditions(wall)
        ),
    );
}

/// A field whose value is known by column and row, on a mesh cut at `cut`.
fn by_cell(cut: usize, value: impl Fn(f64, f64) -> String, kind: &str) -> String {
    let h = SIDE / N as f64;
    let mut out = format!("nonuniform List<{kind}> {}\n(\n", N * N);
    for c in 0..N * N {
        let x = (((c % N) + cut) as f64 + 0.5) * h;
        let y = ((c / N) as f64 + 0.5) * h;
        writeln!(out, "{}", value(x, y)).unwrap();
    }
    out.push(')');
    out
}

fn dictionaries(dir: &Path, solver: &str, end: &str, model: &str, solution: &str) {
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application {solver}; startFrom latestTime; startTime 0; stopAt endTime; \
             {end} writeControl timeStep; writeFormat ascii; writePrecision 17; timePrecision 8;"
        ),
    );
    let steady = solver == "simpleFoam";
    // icoFoam has only linear fluxes, without corrections.
    let (flux, convection, angles) = match solver {
        "icoFoam" => ("", "linear", "uncorrected"),
        _ => ("skewCorrected ", "linearUpwind grad(U)", "corrected"),
    };
    let (ddt, bounded) = if steady {
        ("steadyState", "bounded ")
    } else {
        ("Euler", "")
    };
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default {ddt}; }} \
             gradSchemes {{ default Gauss linear; grad(U) Gauss skewCorrected linear; }} \
             divSchemes {{ default none; div(phi,U) {bounded}Gauss {convection}; \
             div(phi,T) {bounded}Gauss linearUpwind grad(T); \
             div(phi,k) {bounded}Gauss upwind; div(phi,omega) {bounded}Gauss upwind; \
             div((nuEff*dev2(T(grad(U))))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear {angles}; }} \
             interpolationSchemes {{ default linear; flux(HbyA) {flux}linear; }} \
             snGradSchemes {{ default {angles}; }} wallDist {{ method meshWave; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               \"p.*\" {{ solver PCG; preconditioner DIC; tolerance 1e-13; relTol 0; }} \
               \"(U|T|k|omega).*\" {{ solver PBiCGStab; preconditioner DILU; tolerance 1e-13; \
               relTol 0; }} }} {solution}"
        ),
    );
    write(
        &dir.join("constant/transportProperties"),
        &format!("{HEADER}transportModel Newtonian; nu 0.05; Pr 0.7;"),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}{model}"),
    );
}

/// Compares the fields of two runs cell by cell, the second cut `cut` cells further right.
fn same_flow(a: &Path, b: &Path, time: &str, cut: usize, scalars: &[&str], tolerance: f64) {
    let there = |c: usize| c / N * N + (c % N + cut) % N;
    let read = |dir: &Path| {
        let u = VectorField::read(dir.join(time).join("U")).unwrap();
        u.internal.expand(N * N).unwrap()
    };
    let (ua, ub) = (read(a), read(b));
    let speed = ua.iter().map(|u| u.norm()).fold(0.0, f64::max);
    assert!(speed > 0.1, "the flow stopped");
    let worst = (0..N * N)
        .map(|c| (ub[c] - ua[there(c)]).norm() / speed)
        .fold(0.0, f64::max);
    assert!(worst < tolerance, "U differs by {worst:e}");
    for name in scalars {
        let read = |dir: &Path| {
            let s = ScalarField::read(dir.join(time).join(name)).unwrap();
            s.internal.expand(N * N).unwrap()
        };
        let (sa, sb) = (read(a), read(b));
        // The pressure is held in one cell, which the cut moves.
        let base = if *name == "p" {
            sb[0] - sa[there(0)]
        } else {
            0.0
        };
        let size = sa.iter().map(|s| s.abs()).fold(1e-300, f64::max);
        let worst = (0..N * N)
            .map(|c| (sb[c] - base - sa[there(c)]).abs() / size)
            .fold(0.0, f64::max);
        assert!(worst < tolerance, "{name} differs by {worst:e}");
    }
}

/// Vortices carried along by a wind, in a square that repeats both ways.
fn vortices(dir: &Path, cut: usize) {
    uneven_mesh(dir, cut, false);
    let u = by_cell(
        cut,
        |x, y| {
            let (u, v) = (0.7 + x.sin() * y.cos(), 0.3 - x.cos() * y.sin());
            format!("({u:e} {v:e} 0)")
        },
        "vector",
    );
    write(
        &dir.join("0/U"),
        &format!(
            "FoamFile {{ version 2.0; format ascii; class volVectorField; object U; }}\n\
             dimensions [0 1 -1 0 0 0 0]; internalField {u};\n{}",
            conditions(None)
        ),
    );
    scalar(dir, "p", "[0 2 -2 0 0 0 0]", "uniform 0", None);
    let t = by_cell(cut, |x, y| format!("{:e}", x.cos() + y.sin()), "scalar");
    scalar(dir, "T", "[0 0 0 1 0 0 0]", &t, None);
}

#[test]
fn where_a_flow_periodic_both_ways_is_cut_does_not_matter() {
    let laminar = "simulationType laminar;";
    for solver in ["pimpleFoam", "icoFoam"] {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        for (dir, cut) in dirs.iter().zip([0, 5]) {
            let dir = dir.path();
            vortices(dir, cut);
            let word = if solver == "icoFoam" {
                "PISO"
            } else {
                "PIMPLE"
            };
            dictionaries(
                dir,
                solver,
                "endTime 0.5; deltaT 0.05; writeInterval 5;",
                laminar,
                &format!(
                    "{word} {{ nCorrectors 3; nNonOrthogonalCorrectors 2; pRefCell 0; pRefValue 0; }}"
                ),
            );
            // The second run stops half way and goes on from what it wrote.
            let control = dir.join("system/controlDict");
            let text = std::fs::read_to_string(&control).unwrap();
            let run = || {
                let case = Case::open(dir).unwrap();
                match solver {
                    "icoFoam" => ico::run(&case, |_| {}).unwrap().len(),
                    _ => pimple::run(&case, |_| {}).unwrap().len(),
                }
            };
            if cut > 0 {
                std::fs::write(&control, text.replace("endTime 0.5", "endTime 0.25")).unwrap();
                run();
                std::fs::write(&control, &text).unwrap();
            }
            run();
        }
        let scalars: &[&str] = if solver == "icoFoam" {
            &["p"]
        } else {
            &["p", "T"]
        };
        same_flow(dirs[0].path(), dirs[1].path(), "0.5", 5, scalars, 1e-9);
    }
}

const FORCE: &str = "momentumSource { type meanVelocityForce; active yes; selectionMode all; \
                     fields (U); Ubar (1 0 0); }";

/// A turbulent stream between two walls, kept going by a force.
fn stream(dir: &Path, cut: usize, end: &str) {
    uneven_mesh(dir, cut, true);
    write(
        &dir.join("0/U"),
        &format!(
            "FoamFile {{ version 2.0; format ascii; class volVectorField; object U; }}\n\
             dimensions [0 1 -1 0 0 0 0]; internalField uniform (1 0 0);\n{}",
            conditions(Some("type noSlip;"))
        ),
    );
    scalar(
        dir,
        "p",
        "[0 2 -2 0 0 0 0]",
        "uniform 0",
        Some("type zeroGradient;"),
    );
    for (name, dims, value, wall) in [
        ("k", "[0 2 -2 0 0 0 0]", "0.02", "kqRWallFunction"),
        ("omega", "[0 0 -1 0 0 0 0]", "2", "omegaWallFunction"),
        ("nut", "[0 2 -1 0 0 0 0]", "0.01", "nutkWallFunction"),
    ] {
        let value = format!("uniform {value}");
        let wall = format!("type {wall}; value {value};");
        scalar(dir, name, dims, &value, Some(&wall));
    }
    dictionaries(
        dir,
        "simpleFoam",
        &format!("endTime {end}; deltaT 1; writeInterval 30;"),
        "simulationType RAS; RAS { RASModel kOmegaSST; turbulence on; }",
        "SIMPLE { consistent yes; nNonOrthogonalCorrectors 1; pRefCell 0; pRefValue 0; } \
         relaxationFactors { equations { U 0.8; k 0.7; omega 0.7; } }",
    );
    let file = dir.join("constant/transportProperties");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("nu 0.05", "nu 1e-3")).unwrap();
    write(&dir.join("constant/fvOptions"), &format!("{HEADER}{FORCE}"));
}

#[test]
fn where_a_turbulent_stream_is_cut_does_not_matter() {
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    for (dir, cut) in dirs.iter().zip([0, 5]) {
        let dir = dir.path();
        // The second run stops half way and goes on, force included.
        for end in if cut > 0 {
            &["30", "60"][..]
        } else {
            &["60"][..]
        } {
            if *end == "60" && cut > 0 {
                let file = dir.join("system/controlDict");
                let text = std::fs::read_to_string(&file).unwrap();
                std::fs::write(&file, text.replace("endTime 30", "endTime 60")).unwrap();
            } else {
                stream(dir, cut, end);
            }
            simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
        }
    }
    same_flow(
        dirs[0].path(),
        dirs[1].path(),
        "60",
        5,
        &["p", "k", "omega", "nut"],
        1e-8,
    );
}

/// The force of a run, as it is kept.
fn force(dir: &Path, time: &str) -> f64 {
    let path = dir.join(time).join("uniform/momentumSourceProperties");
    let text = std::fs::read_to_string(path).unwrap();
    let (_, tail) = text.split_once("gradient ").unwrap();
    tail.split(';').next().unwrap().trim().parse().unwrap()
}

const ROWS: usize = 40;

/// Laminar flow between plane walls 1 apart, two cells long.
fn channel(dir: &Path) {
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(0.5, 1.0, 0.1),
    };
    let mut raw = structured_box_raw(bounds, [2, ROWS, 1]).unwrap();
    let names = ["left", "right", "bottom", "top", "back", "front"];
    let kinds = ["cyclic", "cyclic", "wall", "wall", "empty", "empty"];
    for ((patch, name), kind) in raw.patches.iter_mut().zip(names).zip(kinds) {
        patch.name = name.into();
        patch.kind = kind.into();
        patch.groups = vec![];
        if kind == "cyclic" {
            let twin = if name == "left" { "right" } else { "left" };
            patch.dict.insert(
                "neighbourPatch",
                Entry::Values(vec![Value::Word(twin.into())]),
            );
        }
    }
    raw.write_case(dir).unwrap();
    write(
        &dir.join("0/U"),
        &format!(
            "FoamFile {{ version 2.0; format ascii; class volVectorField; object U; }}\n\
             dimensions [0 1 -1 0 0 0 0]; internalField uniform (0 0 0);\n{}",
            conditions(Some("type noSlip;"))
        ),
    );
    scalar(
        dir,
        "p",
        "[0 2 -2 0 0 0 0]",
        "uniform 0",
        Some("type zeroGradient;"),
    );
    dictionaries(
        dir,
        "simpleFoam",
        "endTime 2000; deltaT 1; writeInterval 2000;",
        "simulationType laminar;",
        "SIMPLE { consistent yes; pRefCell 0; pRefValue 0; residualControl { p 1e-9; U 1e-9; } } \
         relaxationFactors { equations { U 0.9; } }",
    );
    write(&dir.join("system/fvOptions"), &format!("{HEADER}{FORCE}"));
}

/// `G = 12 ν U / H²`, and a parabola.
#[test]
fn a_laminar_channel_takes_the_force_it_should() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    channel(dir);
    let steps = simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    assert!(steps.len() < 500, "{} iterations", steps.len());
    let last = &steps.last().unwrap().time;
    let exact = 12.0 * 0.05;
    let g = force(dir, last);
    assert!((g / exact - 1.0).abs() < 2e-3, "G = {g}, not {exact}");
    let u = VectorField::read(dir.join(last).join("U")).unwrap();
    let u = u.internal.expand(2 * ROWS).unwrap();
    for j in 0..ROWS {
        let y = (j as f64 + 0.5) / ROWS as f64;
        let exact = 6.0 * y * (1.0 - y);
        assert!((u[2 * j].x - exact).abs() < 2e-3, "u({y}) = {}", u[2 * j].x);
    }
    let mean: f64 = u.iter().map(|u| u.x).sum::<f64>() / u.len() as f64;
    assert!((mean - 1.0).abs() < 1e-9, "mean {mean}");
}

/// The number of `uniform/periodicHeat`.
fn kept(dir: &Path, time: &str, key: &str) -> f64 {
    let text = std::fs::read_to_string(dir.join(time).join("uniform/periodicHeat")).unwrap();
    let (_, tail) = text.split_once(&format!("\n{key} ")).unwrap();
    tail.split(';').next().unwrap().trim().parse().unwrap()
}

fn heated(dir: &Path, wall: &str) {
    scalar(dir, "T", "[0 0 0 1 0 0 0]", "uniform 300", Some(wall));
    let file = dir.join("constant/transportProperties");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text} rhoCp 1000;")).unwrap();
    write(
        &dir.join("constant/periodicHeat"),
        &format!("{HEADER}bulkTemperature 300;"),
    );
}

const HOT: &str = "type fixedValue; value uniform 400;";
const FLUX: &str =
    "type turbulentHeatFluxTemperature; heatSource flux; q uniform 500; value uniform 300;";

/// Heat between plane walls far from the inlet, in closed form (Shah and London): with the walls
/// at one temperature `Nu = 7.5407`, with the same flux from both `Nu = 140/17`.
#[test]
fn a_heated_channel_takes_the_heat_it_should() {
    for (wall, exact) in [(HOT, 7.5407), (FLUX, 140.0 / 17.0)] {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        channel(dir);
        // A Prandtl number high enough for the heat to go only with the flow.
        let file = dir.join("constant/transportProperties");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("Pr 0.7", "Pr 50")).unwrap();
        heated(dir, wall);
        let file = dir.join("system/fvSolution");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("U 1e-9;", "U 1e-9; T 1e-9;")).unwrap();
        let steps = simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
        assert!(steps.len() < 1500, "{} iterations", steps.len());
        let last = &steps.last().unwrap().time;
        let (alpha, length) = (0.05 / 50.0, 0.5);
        let nusselt = if wall == HOT {
            // What is left falls as exp(−2 h x / (ρ c_p U H)).
            -kept(dir, last, "ratio").ln() / (2.0 * length) * 2.0 / alpha
        } else {
            let rise = kept(dir, last, "rise");
            assert!((rise - 2.0 * 0.5 * length).abs() < 1e-6, "rise {rise}");
            let t = ScalarField::read(dir.join(last).join("T")).unwrap();
            let u = VectorField::read(dir.join(last).join("U")).unwrap();
            let t = t.internal.expand(2 * ROWS).unwrap();
            let u = u.internal.expand(2 * ROWS).unwrap();
            let flow: f64 = u.iter().step_by(2).map(|u| u.x).sum();
            let carried: f64 = u.iter().zip(&t).step_by(2).map(|(u, t)| u.x * t).sum();
            // The wall is half a cell from the first one, along the known gradient.
            let gradient = 0.5 / alpha;
            let at_wall = t[0] + gradient * 0.5 / ROWS as f64;
            gradient * 2.0 / (at_wall - carried / flow)
        };
        assert!(
            (nusselt / exact - 1.0).abs() < 5e-3,
            "Nu = {nusselt}, not {exact}"
        );
    }
}

/// Where the heated stream is cut must not matter either, but for what the bulk temperature is
/// measured at: from one cut to the other the temperature takes the same step everywhere, and
/// one period more in the cells that are now a period on.
#[test]
fn where_a_heated_stream_is_cut_does_not_matter() {
    const CUT: usize = 5;
    for wall in [HOT, FLUX] {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let mut fields = Vec::new();
        let mut period = 0.0;
        for (dir, cut) in dirs.iter().zip([0, CUT]) {
            let dir = dir.path();
            stream(dir, cut, "600");
            heated(dir, wall);
            simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
            let t = ScalarField::read(dir.join("600/T")).unwrap();
            fields.push(t.internal.expand(N * N).unwrap());
            let key = if wall == HOT { "ratio" } else { "rise" };
            let now = kept(dir, "600", key);
            assert!(
                cut == 0 || (now / period - 1.0_f64).abs() < 1e-8,
                "{now} {period}"
            );
            period = now;
        }
        // The step from one to the other: a factor on what is left, or a difference.
        let step = |c: usize| {
            let there = c / N * N + (c % N + CUT) % N;
            let on = if c % N + CUT >= N { 1.0 } else { 0.0 };
            let (a, b) = (fields[0][there], fields[1][c]);
            if wall == HOT {
                (b - 400.0) / ((a - 400.0) * period.powf(on))
            } else {
                b - a - period * on
            }
        };
        let first = step(0);
        let worst = (0..N * N)
            .map(|c| (step(c) - first).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-6, "{wall}: {worst:e}, period {period}");
        assert!(
            (first - f64::from(wall == HOT)).abs() > 1e-4,
            "nothing changed"
        );
    }
}

/// What the engine does not do is said, not left out.
#[test]
fn what_is_not_understood_is_refused() {
    let refused = |change: &dyn Fn(&Path)| {
        let dir = tempfile::tempdir().unwrap();
        stream(dir.path(), 0, "2");
        change(dir.path());
        simple::run(&Case::open(dir.path()).unwrap(), |_| {})
            .unwrap_err()
            .to_string()
    };
    let option = |from: &'static str, to: &'static str| {
        move |dir: &Path| {
            let text = format!("{HEADER}{}", FORCE.replace(from, to));
            write(&dir.join("constant/fvOptions"), &text);
        }
    };
    assert!(refused(&option("Ubar (1 0 0)", "Ubar (0 0 0)")).contains("Ubar"));
    assert!(refused(&option("Ubar (1 0 0);", "")).contains("Ubar"));
    assert!(
        refused(&option("selectionMode all", "selectionMode cellZone")).contains("selectionMode")
    );
    assert!(refused(&option("fields (U)", "fields (T)")).contains("fields"));
    assert!(refused(&option("meanVelocityForce", "limitVelocity")).contains("fvOptions"));
    let heat = |wall: &'static str| refused(&|dir: &Path| heated(dir, wall));
    assert!(heat("type fixedValue; value uniform 300;").contains("temperature of the walls"));
    // Walls of two kinds, or at two temperatures.
    for other in [FLUX, "type fixedValue; value uniform 350;"] {
        let text = refused(&|dir| {
            heated(dir, HOT);
            let file = dir.join("0/T");
            let text = std::fs::read_to_string(&file).unwrap();
            let top = format!("top {{ {HOT} }}");
            assert!(text.contains(&top));
            std::fs::write(&file, text.replace(&top, &format!("top {{ {other} }}"))).unwrap();
        });
        assert!(
            text.contains("periodicHeat") && text.contains("fixed temperature"),
            "{text}"
        );
    }
    // A condition that does not say it is periodic on a patch that is.
    let text = refused(&|dir| {
        let file = dir.join("0/U");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            text.replace("left { type cyclic; }", "left { type zeroGradient; }"),
        )
        .unwrap();
    });
    assert!(text.contains("left") && text.contains("cyclic"), "{text}");
}

/// Runs `dir` with `simpleFoam` changed for `pimpleFoam`, to `end` in steps of `step`.
fn in_time(dir: &Path, end: f64, step: f64, writes: usize) {
    let file = dir.join("system/controlDict");
    let text = std::fs::read_to_string(&file).unwrap();
    let (head, _) = text.split_once("endTime ").unwrap();
    let head = head.replace("simpleFoam", "pimpleFoam");
    std::fs::write(
        &file,
        format!(
            "{head}endTime {end}; deltaT {step}; writeInterval {writes}; writeControl timeStep; \
             writeFormat ascii; writePrecision 17; timePrecision 8;"
        ),
    )
    .unwrap();
    let file = dir.join("system/fvSchemes");
    let text = std::fs::read_to_string(&file).unwrap();
    let text = text
        .replace("default steadyState", "default backward")
        .replace("bounded Gauss", "Gauss");
    std::fs::write(&file, text).unwrap();
    let file = dir.join("system/fvSolution");
    let text = std::fs::read_to_string(&file).unwrap();
    let (solvers, _) = text.split_once("SIMPLE").unwrap();
    std::fs::write(
        &file,
        format!(
            "{solvers} PIMPLE {{ nCorrectors 2; nNonOrthogonalCorrectors 1; pRefCell 0; \
             pRefValue 0; }}"
        ),
    )
    .unwrap();
}

fn run_in_time(dir: &Path) {
    pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
}

fn cells(dir: &Path, time: &str, name: &str, n: usize) -> Vec<f64> {
    let field = ScalarField::read(dir.join(time).join(name)).unwrap();
    field.internal.expand(n).unwrap()
}

/// A flow that does not change, solved in time, ends where the steady solver goes: the number that
/// takes one period into the next, and every temperature.
#[test]
fn a_heated_channel_solved_in_time_ends_where_the_steady_one_does() {
    for (wall, key) in [(HOT, "ratio"), (FLUX, "rise")] {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let [steady, timed] = [dirs[0].path(), dirs[1].path()];
        for dir in [steady, timed] {
            channel(dir);
            heated(dir, wall);
        }
        let file = steady.join("system/fvSolution");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("U 1e-9;", "U 1e-10; T 1e-10;")).unwrap();
        let steps = simple::run(&Case::open(steady).unwrap(), |_| {}).unwrap();
        let last = &steps.last().unwrap().time;
        in_time(timed, 200.0, 0.05, 4000);
        run_in_time(timed);
        let (a, b) = (kept(steady, last, key), kept(timed, "200", key));
        assert!((a / b - 1.0).abs() < 3e-5, "{key}: {a} steady, {b} in time");
        let of = |dir, time| cells(dir, time, "T", 2 * ROWS);
        let worst = of(steady, last)
            .iter()
            .zip(of(timed, "200"))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(worst < 3e-3, "{key}: T differs by {worst:e} K");
    }
}

/// A flow with vortices between two heated walls, which changes all the time. The walls give a known
/// heat, so the temperature takes one more kelvin every period.
fn unsteady(dir: &Path, cut: usize) {
    stream(dir, cut, "1");
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;"),
    );
    let u = by_cell(
        cut,
        |x, y| {
            let (s, c) = (0.5 * y).sin_cos();
            format!(
                "({:e} {:e} 0)",
                1.0 + x.sin() * s * c,
                0.8 * x.cos() * s * s
            )
        },
        "vector",
    );
    let file = dir.join("0/U");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("uniform (1 0 0)", &u)).unwrap();
    heated(dir, FLUX);
    // The same temperature wherever it is cut: the columns keep counting past the period.
    let h = SIDE / N as f64;
    let mut t = format!("nonuniform List<scalar> {}\n(\n", N * N);
    for c in 0..N * N {
        let (x, y) = (((c % N) + cut) as f64 + 0.5, (c / N) as f64 + 0.5);
        writeln!(
            t,
            "{:e}",
            300.0 + x / N as f64 + (x * h).sin() * (y * h).cos()
        )
        .unwrap();
    }
    t.push(')');
    // And on the walls, whose temperature is not known before the first step.
    let on_walls: Vec<String> = (0..N)
        .map(|i| format!("{:e}", 300.0 + ((i + cut) as f64 + 0.5) / N as f64))
        .collect();
    let on_walls = format!("value nonuniform List<scalar> {N} ({})", on_walls.join(" "));
    let file = dir.join("0/T");
    let text = std::fs::read_to_string(&file).unwrap();
    let text = text.replace("internalField uniform 300", &format!("internalField {t}"));
    std::fs::write(&file, text.replace("value uniform 300", &on_walls)).unwrap();
}

/// At every instant of a flow that changes, where it is cut moves the temperature by one number
/// everywhere, and by a period more in the cells that are now a period on.
#[test]
fn where_a_heated_flow_is_cut_does_not_matter_while_it_changes() {
    const CUT: usize = 5;
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    for (dir, cut) in dirs.iter().zip([0, CUT]) {
        unsteady(dir.path(), cut);
        in_time(dir.path(), 2.0, 0.05, 10);
        run_in_time(dir.path());
    }
    for time in ["0.5", "1", "2"] {
        let [a, b] = [0, 1].map(|i: usize| cells(dirs[i].path(), time, "T", N * N));
        let rise = kept(dirs[0].path(), time, "rise");
        assert!((rise - 1.0).abs() < 2e-3, "rise {rise}");
        let step = |c: usize| {
            let there = c / N * N + (c % N + CUT) % N;
            b[c] - a[there] - if c % N + CUT >= N { rise } else { 0.0 }
        };
        let worst = (0..N * N)
            .map(|c| (step(c) - step(0)).abs())
            .fold(0.0, f64::max);
        // On cells this coarse the flow through the cut changes by a thousandth as it goes, and the
        // period of the temperature with it.
        assert!(worst < 2e-3, "{time}: {worst:e}");
    }
    // It does change.
    let [a, b] = ["1", "2"].map(|t| cells(dirs[0].path(), t, "T", N * N));
    let moved = a
        .iter()
        .zip(&b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(moved > 0.05, "{moved}");
}

/// A run in time that stops and goes on gives what one that does not stop gives.
#[test]
fn a_heated_flow_goes_on_from_where_it_stopped() {
    for wall in [HOT, FLUX] {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        for (dir, ends) in dirs.iter().zip([&[1.0][..], &[0.5, 1.0]]) {
            let dir = dir.path();
            unsteady(dir, 0);
            if wall == HOT {
                heated(dir, HOT);
            }
            in_time(dir, 1.0, 0.05, 10);
            let file = dir.join("system/controlDict");
            let text = std::fs::read_to_string(&file).unwrap();
            for end in ends {
                std::fs::write(
                    &file,
                    text.replace("endTime 1;", &format!("endTime {end};")),
                )
                .unwrap();
                run_in_time(dir);
            }
        }
        let [a, b] = [0, 1].map(|i: usize| cells(dirs[i].path(), "1", "T", N * N));
        let worst = a
            .iter()
            .zip(&b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-7, "{wall}: {worst:e}");
    }
}

/// The means of a run hold the temperature of every step after their start and the force that
/// drove it, also across a stop.
#[test]
fn the_means_of_a_heated_flow_are_those_of_its_steps() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    unsteady(dir, 0);
    in_time(dir, 1.0, 0.05, 1);
    let file = dir.join("system/controlDict");
    let text = std::fs::read_to_string(&file).unwrap()
        + " functions { means { type fieldAverage; timeStart 0.525; fields (U p T); } }";
    for end in [0.8, 1.0] {
        std::fs::write(
            &file,
            text.replace("endTime 1;", &format!("endTime {end};")),
        )
        .unwrap();
        run_in_time(dir);
    }
    let steps = [
        "0.55", "0.6", "0.65", "0.7", "0.75", "0.8", "0.85", "0.9", "0.95", "1",
    ];
    let n = steps.len() as f64;
    let mut expected = vec![0.0; N * N];
    for step in steps {
        for (sum, t) in expected.iter_mut().zip(cells(dir, step, "T", N * N)) {
            *sum += t / n;
        }
    }
    let found = cells(dir, "1", "TMean", N * N);
    let worst = found
        .iter()
        .zip(&expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(worst < 1e-9, "{worst:e}");
    let number = |file: &str, key: &str, inside: Option<&str>| {
        let (_, dict) = vortia_foamfile::FoamFile::open(dir.join(file))
            .and_then(|f| f.dictionary())
            .unwrap();
        let dict = inside.map_or(Some(&dict), |name| dict.dict(name));
        dict.and_then(|d| d.scalar(key)).unwrap()
    };
    let force = std::fs::read_dir(dir.join("1/uniform"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|name| name.ends_with("Properties"))
        .unwrap();
    let mean = steps
        .iter()
        .map(|t| number(&format!("{t}/uniform/{force}"), "gradient", None) / n)
        .sum::<f64>();
    let averaged = number("1/uniform/fieldAverage", "gradient", Some("means"));
    assert!(
        (averaged - mean).abs() < 1e-9 * mean.abs().max(1e-3),
        "{averaged} {mean}"
    );
}
