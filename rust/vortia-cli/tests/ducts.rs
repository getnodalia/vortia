//! Heated ducts the way a user makes them: a case from `vortia-cases`, run by `vortia-solvers` and
//! read by `vortia-post`, against the exact laminar solutions and, in turbulent flow, Gnielinski's
//! correlation for the heat and Petukhov's for the friction.

use std::path::Path;

use vortia_cases::{Duct, DuctSection, DuctWall, Geometry};
use vortia_post::{Case, DuctReport};

fn write(dir: &Path, duct: &Duct) {
    vortia_cases::create(dir, &Geometry::Duct(duct.clone())).expect("the duct is written");
}

/// Runs the case and reads it; it must settle on its own.
fn read(dir: &Path) -> DuctReport {
    let case = vortia_solvers::Case::open(dir).expect("the solver opens it");
    let mut settled = false;
    vortia_solvers::run(&case, |line| settled |= line.contains("solution converged"))
        .expect("the run finishes");
    assert!(settled, "it did not settle");
    let case = Case::open(dir).expect("the results open");
    let time = case.latest_time().expect("a time was written");
    case.duct(&time, "wall").expect("the duct is read")
}

fn solve(duct: &Duct) -> DuctReport {
    let dir = tempfile::tempdir().expect("a folder");
    write(dir.path(), duct);
    read(dir.path())
}

/// The Nusselt number and the friction where the flow has settled.
fn developed(report: &DuctReport) -> (f64, f64) {
    let end = report.developed().expect("the duct has sections");
    (end.nusselt, end.friction)
}

#[track_caller]
fn near(what: &str, found: f64, reference: f64, percent: f64) {
    let off = 100.0 * (found / reference - 1.0);
    assert!(
        off.abs() < percent,
        "{what}: {found} is {off:+.2} % from {reference}"
    );
}

/// `Nu` and `f` of a smooth pipe.
fn correlation(report: &DuctReport) -> (f64, f64) {
    let heat = vortia_eng::thermal::gnielinski(report.reynolds, report.prandtl, 1.0, 1.0);
    (
        heat.expect("in its range").nu,
        vortia_eng::thermal::petukhov_friction(report.reynolds),
    )
}

/// A laminar duct of air, a hundred diameters long.
fn laminar(section: DuctSection, wall: DuctWall) -> Duct {
    Duct {
        viscosity: 2.0e-5,
        prandtl: 0.7,
        length: 2.0,
        wall,
        ..Duct::new(section)
    }
}

#[test]
fn laminar_ducts_give_the_exact_heat_and_friction() {
    let (held, flux) = (DuctWall::Temperature(320.0), DuctWall::HeatFlux(1000.0));
    // Shah and London (1978).
    for (section, wall, nusselt, constant) in [
        (DuctSection::Pipe, held, 3.657, 64.0),
        (DuctSection::Pipe, flux, 4.364, 64.0),
        (DuctSection::Channel, held, 7.541, 96.0),
        (DuctSection::Channel, flux, 8.235, 96.0),
    ] {
        let duct = laminar(section, wall);
        let report = solve(&duct);
        let (nu, f) = developed(&report);
        near("Nu", nu, nusselt, 0.5);
        near("f", f, constant / report.reynolds, 0.5);
        assert_eq!(report.round, section == DuctSection::Pipe);
        assert_eq!(report.wall_is_isothermal(), wall == held);
        if let DuctWall::HeatFlux(q) = wall {
            // What the fluid gains between two sections is what the wall gave it between them.
            let (a, b) = (
                &report.stations[10],
                &report.stations[report.stations.len() - 10],
            );
            let rise =
                4.0 * q * (b.x - a.x) / (duct.rho_cp * duct.speed * report.hydraulic_diameter);
            near(
                "the rise",
                b.bulk_temperature - a.bulk_temperature,
                rise,
                0.5,
            );
        }
    }
}

#[test]
fn water_with_wall_functions_takes_the_heat_of_the_correlation() {
    // With the eddies' diffusivity at the wall taken as nu_t/Prt, as before, this gave twice it.
    let duct = Duct {
        speed: 5.0,
        y_plus: 40.0,
        ..Duct::new(DuctSection::Pipe)
    };
    let report = solve(&duct);
    let ((nu, f), (nu_ref, f_ref)) = (developed(&report), correlation(&report));
    near("Nu", nu, nu_ref, 9.0);
    near("f", f, f_ref, 9.0);
    assert!(report.y_plus > 30.0, "{}", report.y_plus);
    // The heat read at the wall is the one the solver put in: the fluid warms by it.
    let s = &report.stations;
    let given: f64 = s
        .windows(2)
        .map(|w| 0.5 * (w[0].heat_flux + w[1].heat_flux) * (w[1].x - w[0].x))
        .sum();
    let rise = s[s.len() - 1].bulk_temperature - s[0].bulk_temperature;
    near(
        "the rise",
        rise,
        4.0 * given / (duct.speed * report.hydraulic_diameter),
        1.0,
    );
}

#[test]
fn the_wall_law_and_a_mesh_that_reaches_the_wall_agree() {
    for (viscosity, prandtl, speed) in [(8.58e-7, 5.83, 1.0), (1.6e-5, 0.707, 40.0)] {
        let resolved = Duct {
            viscosity,
            prandtl,
            speed,
            ..Duct::new(DuctSection::Channel)
        };
        let report = solve(&resolved);
        near("Nu", developed(&report).0, correlation(&report).0, 8.0);
        let modelled = Duct {
            // The same fluid faster: at this speed there is room for wall functions.
            speed: 5.0 * speed,
            y_plus: 40.0,
            ..resolved
        };
        let report = solve(&modelled);
        near("Nu", developed(&report).0, correlation(&report).0, 8.0);
    }
}

/// The same water with another turbulence model, its files changed by hand as a user would.
#[test]
fn k_epsilon_follows_the_flow_at_the_outlet_and_gives_the_heat() {
    let dir = tempfile::tempdir().expect("a folder");
    let duct = Duct {
        speed: 5.0,
        y_plus: 40.0,
        ..Duct::new(DuctSection::Channel)
    };
    write(dir.path(), &duct);
    let file = |name: &str| dir.path().join(name);
    let change = |name: &str, from: &str, to: &str| {
        let text = std::fs::read_to_string(file(name)).expect("the file is there");
        assert!(text.contains(from), "{name} has no {from}");
        std::fs::write(file(name), text.replace(from, to)).expect("it is written");
    };
    change("constant/turbulenceProperties", "kOmegaSST", "kEpsilon");
    change("system/fvSchemes", "omega", "epsilon");
    change("system/fvSolution", "omega", "epsilon");
    let (k, length) = (1.5 * (0.05_f64 * duct.speed).powi(2), 0.07 * 0.02);
    let epsilon = 0.09_f64.powf(0.75) * k.powf(1.5) / length;
    let text = format!(
        "FoamFile {{ version 2.0; format ascii; class volScalarField; object epsilon; }}\n\
         dimensions [0 2 -3 0 0 0 0]; internalField uniform {epsilon};\n\
         boundaryField {{\n\
           inlet {{ type turbulentMixingLengthDissipationRateInlet; mixingLength {length}; value uniform {epsilon}; }}\n\
           outlet {{ type inletOutlet; inletValue uniform {epsilon}; value uniform {epsilon}; }}\n\
           wall {{ type epsilonWallFunction; value uniform {epsilon}; }}\n\
           centre {{ type symmetryPlane; }}\n\
           frontAndBack {{ type empty; }}\n\
         }}\n"
    );
    std::fs::write(file("0/epsilon"), text).expect("it is written");
    std::fs::remove_file(file("0/omega")).expect("it was there");
    let report = read(dir.path());
    let ((nu, f), (nu_ref, f_ref)) = (developed(&report), correlation(&report));
    near("Nu", nu, nu_ref, 6.0);
    near("f", f, f_ref, 6.0);
}

#[test]
fn a_heat_flux_needs_the_heat_capacity_of_the_fluid() {
    let dir = tempfile::tempdir().expect("a folder");
    let duct = laminar(DuctSection::Channel, DuctWall::HeatFlux(1000.0));
    write(dir.path(), &duct);
    let path = dir.path().join("constant/transportProperties");
    let text = std::fs::read_to_string(&path).expect("the file is there");
    let without: String = text
        .lines()
        .filter(|l| !l.starts_with("rhoCp"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(&path, without).expect("it is written");
    let case = vortia_solvers::Case::open(dir.path()).expect("the solver opens it");
    let error = vortia_solvers::run(&case, |_| {}).expect_err("no rhoCp");
    assert!(error.to_string().contains("rhoCp"), "{error}");
}

#[test]
fn only_a_wall_along_the_flow_can_be_read_as_a_duct() {
    let dir = tempfile::tempdir().expect("a folder");
    write(
        dir.path(),
        &laminar(DuctSection::Channel, DuctWall::Temperature(320.0)),
    );
    let case = Case::open(dir.path()).expect("the case opens");
    assert!(case.duct("0", "nowhere").is_err());
    assert!(case.duct("0", "inlet").is_err());
    assert!(case.duct("7", "wall").is_err());
}
