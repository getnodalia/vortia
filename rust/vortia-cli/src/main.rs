//! `vortia`: the command-line front end of Vortia's engine.
//!
//! Today it reads a case's mesh and reports on it the way OpenFOAM's
//! `checkMesh` does, so the two can be compared on the same case. It grows a
//! subcommand per engine stage as the stages land.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use vortia_core::Vec3;
use vortia_fields::{Field, FieldValue};
use vortia_foamfile::FoamFile;
use vortia_mesh::check::{NON_ORTH_THRESHOLD, SKEW_THRESHOLD, Stat};
use vortia_mesh::{MeshGeometry, PolyMesh, check};

/// `println!` that ignores a closed stdout: `vortia fields | head` must not
/// panic once `head` has what it wants.
macro_rules! out {
    ($($arg:tt)*) => {{
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

/// A line on stderr saying what went wrong, in the language of the terminal.
macro_rules! fail {
    ($($arg:tt)*) => {{
        eprintln!("vortia: {}", crate::say(&format!($($arg)*)));
    }};
}

mod calc;
mod convergence;
mod forces;
mod new;
mod nozzle;
mod post;
mod repair;
mod section;
mod sketch;
mod solid;
mod structure;
mod study;

const USAGE: &str = "usage: vortia new channel|heated-pipe|heated-channel|tube-bank|tube-bank-inline|stirred-tank|impeller|elbow|cavity|enclosure|plate|airfoil|airfoil-compressible|nozzle|nozzle-wedge|jet DIR [NAME=VALUE...]\n\
    \x20      vortia new sketch DIR FILE [planar|axisymmetric] [segments=N] [NAME=VALUE...]\n\
    \x20      vortia new region DIR FILE.sketch|.dxf [scale=F] [NAME=VALUE...]\n\
    \x20      vortia new section DIR FILE.dxf [upstream=F] [downstream=F] [lateral=F] [scale=F] [NAME=VALUE...]\n\
    \x20      vortia new body DIR FILE.stl|.obj|.ply|.gltf|.glb|.step [scale=F] [NAME=VALUE...]\n\
    \x20      vortia new inside DIR FILE.stl|.obj|.ply|.step [PIECE=inlet|outlet|symmetry|wall]... [PIECE.speed=F] [scale=F] [split=DEGREES] [solid=1] [passage=N] [NAME=VALUE...]\n\
    \x20      vortia new fluent DIR CASE.cas.h5 [DATA.dat.h5] [wedge-angle=DEG] [iterations=N] [turbulence=fluent|kOmegaSST|kOmegaSST-SuzenHoffmann] [order=first|second] [wall-temperature=K|adiabatic]\n\
    \x20      vortia sketch template duct|nozzle|rounded-nozzle|channel-with-block FILE [NAME=VALUE...]\n\
    \x20      vortia sketch info FILE\n\
    \x20      vortia study new DIR FILE.dxf [NAME=VALUE...] | inspect FILE.dxf [scale=F] | run DIR | status DIR\n\
    \x20      vortia calc [list | TOOL [NAME=VALUE...] | help TOOL]\n\
    \x20      vortia struct [examples | sections | example ID | modes|buckling ID|FILE [COUNT] | second-order ID|FILE | convert FROM TO | ID|FILE]\n\
    \x20      vortia solids FILE.inp [displacements]\n\
    \x20      vortia repair FILE OUT.stl [weld=F] [max-hole=N]\n\
    \x20      vortia check-mesh [CASE]\n\
    \x20      vortia fields [CASE [TIME]]\n\
    \x20      vortia solve [CASE]\n\
    \x20      vortia blockmesh [CASE]\n\
    \x20      vortia setfields [CASE]\n\
    \x20      vortia mapfields FROM [CASE] [-time T]\n\
    \x20      vortia gmshtofoam [-keepOrientation] FILE [CASE]\n\
    \x20      vortia workbench --export-csv CASE.cas.h5 DATA.dat.h5 FIELD OUT.csv\n\
    \x20      vortia workbench --export-table CASE.cas.h5 DATA.dat.h5 OUT.csv\n\
    \x20      vortia workbench [--verify-archive] PROJECT.wbpj\n\
    \x20      vortia fluenttofoam [-scale F] [-2D T] [-wedge DEG] [-writeZones] FILE [CASE]\n\
    \x20      vortia cgnstofoam [-scale F] [-2D T] [-writeZones] FILE [CASE]\n\
    \x20      vortia su2tofoam [-scale F] [-2D T] FILE [CASE]\n\
    \x20      vortia foamtofluent [-type PATCH=TYPE]... FILE [CASE]\n\
    \x20      vortia probe CASE FIELD X Y Z [TIME]\n\
    \x20      vortia sample CASE FIELD X0 Y0 Z0 X1 Y1 Z1 POINTS [TIME]\n\
    \x20      vortia around CASE FIELD X0 Y0 Z0 X1 Y1 Z1 POINTS [TIME]\n\
    \x20      vortia streamline CASE FIELD X Y Z [-backward] [TIME]\n\
    \x20      vortia export CASE csv|vtu FILE [TIME [FIELD...]]\n\
    \x20      vortia patch CASE PATCH FIELD [TIME]\n\
    \x20      vortia flux CASE PATCH [TIME]\n\
    \x20      vortia balance CASE [WINDOW]\n\
    \x20      vortia section CASE x|y|z POSITION [-time T] [-density D] [-kinematic] [-reverse]\n\
    \x20             [-pref P] [-rhoref R] [-uref U] [-aref A] [-wedge DEG] [-report json|csv|html FILE]\n\
    \x20      vortia nozzle CASE [FOLDER] [time=T] [exit=X] [ambient=PA] [reference=CHART.csv]...\n\
    \x20      vortia forces CASE WALL[,WALL...] [-time T] [-rho R] [-uref U] [-aref A] [-lref L]\n\
    \x20             [-drag X Y Z] [-lift X Y Z] [-cofr X Y Z] [-report json|csv|html FILE]\n\
    \x20      vortia history CASE [NAME [-from T] [-csv FILE] [-report json|csv FILE]]\n\
    \x20      vortia airfoil CASE [-time T] [-csv FILE]\n\
    \x20      vortia compare NUMBER BASELINE REPORT... [-csv FILE]\n\
    \x20      vortia convergence SIZE=VALUE SIZE=VALUE SIZE=VALUE...\n\
    \x20      vortia volume CASE FIELD [TIME]\n\
    \x20      vortia wall CASE PATCH [TIME]\n\
    \x20      vortia duct CASE PATCH [TIME] [-csv FILE]\n\
    \x20      vortia tube-bank CASE [TIME] [-csv FILE]\n\
    \x20      vortia rotor CASE [TIME] [-density RHO] [-csv FILE]\n\
    \x20      vortia openings CASE [TIME] [-csv FILE]\n\
    \x20      vortia solid CASE [TIME]\n\n\
    new          make a case in DIR: a channel, a planar nozzle or an axisymmetric one,\n\
    \x20            with its mesh, fields and settings (NAME=VALUE changes a size or a condition)\n\
    sketch       a dimensioned wall profile (lines, arcs and dimensions) in a file: start one from a\n\
    \x20            template, or solve one and read its wall; `new sketch` meshes it into a case\n\
    study        a reproducible CFD study of a DXF: the same geometry as potential flow and as viscous\n\
    \x20            RANS on two meshes, with checks, profiles, ParaView files, black-and-white figures and a\n\
    \x20            sealed record that marks results stale when the drawing or settings change\n\
    calc         the engineering toolbox: atmosphere, shocks and nozzles, orbits, wings, heat
    \x20            transfer, pipes and channels; `vortia calc list` names every tool
    struct       beams, frames and trusses: reactions, shear, moment and deflection diagrams,\n\
    \x20            stresses; `modes` gives natural frequencies and mass participation;\n\
    \x20            `buckling` the load factors and `second-order` the P-Δ solution;\n\
    \x20            `convert` turns a model into Nastran (.bdf) or Abaqus (.inp) and back;\n\
    \x20            `vortia struct examples` lists models to start from\n\
    check-mesh   read CASE/constant/polyMesh (default: the current directory)\n\
    \x20            and report its size, geometry and quality\n\
    fields       read every field of TIME (default: the latest), check it\n\
    \x20            fits the mesh and print its range\n\
    solve        run the solver controlDict names (incompressible, compressible, heat)\n\
    blockmesh    mesh CASE/system/blockMeshDict into CASE/constant/polyMesh\n\
    setfields    set the cells of the start time as CASE/system/setFieldsDict says\n\
    mapfields    start CASE from the last solution of FROM (or the one at T), on another mesh\n\
    \x20            of the same place: the fields both have, and not the conditions on the patches\n\
    gmshtofoam   convert a Gmsh .msh file into CASE/constant/polyMesh\n\
    fluenttofoam import mesh only (.msh, .cas.h5, .msh.h5) into CASE/constant/polyMesh;\n\
    \x20            -wedge DEG turns a 2D axisymmetric mesh (axis y = 0) into a wedge\n\
    cgnstofoam   convert a CGNS (ADF) file into CASE/constant/polyMesh\n\
    su2tofoam    convert an SU2 .su2 mesh into CASE/constant/polyMesh\n\
    foamtofluent write CASE/constant/polyMesh as a Fluent .msh file (ASCII)\n\
    probe        the value of FIELD in the cell holding the point\n\
    sample       FIELD along a line, as CSV: distance, point, cell, value\n\
    around       the mean of FIELD around the axis of the rotor along a line, as CSV: distance,\n\
    \x20            radius, height, value; a velocity is split into radial, around and axial\n\
    streamline   the path a particle follows through a vector FIELD, as CSV\n\
    \x20            (x, y, z, speed); -backward follows it upstream\n\
    export        every cell as CSV, or the mesh and fields as a VTK grid for ParaView\n\
    patch        area, integral, average and range of FIELD over a patch\n\
    flux         what flows out through a patch (the sum of phi on it)\n\
    balance      what enters against what leaves over the last WINDOW times (default 10)\n\
    \x20            written, from phi: the net flux as a percentage of the larger side\n\
    section      mass and volume flow, momentum flux, pressure load, power and coefficients\n\
    \x20            through the plane across the domain, and its report as JSON, CSV or HTML\n\
    nozzle       the results of an axisymmetric nozzle in one folder: profiles across the exit and\n\
    \x20            along the axis, maps, mass flow, thrust and theory, as CSV, SVG and a page;\n\
    \x20            `reference` puts a chart exported from Ansys CFD-Post next to them\n\
    forces       force and moment on walls, pressure and viscous, along drag and lift, and as\n\
    \x20            coefficients; its report as JSON, CSV or HTML\n\
    history      what the run recorded as it went (forces, forceCoeffs and probes of controlDict):\n\
    \x20            mean and range of each column and, when it swings, its amplitude, frequency\n\
    \x20            and Strouhal number, and whether its periods repeat; its report as JSON or CSV\n\
    airfoil      lift, drag and moment coefficients of an airfoil case and its Cp and Cf along the\n\
    \x20            surface, as CSV for a plot\n\
    compare      one number of saved reports (section, forces or history) against the first or another,\n\
    \x20            with a warning where their definitions differ; refuses a report that was edited\n\
    convergence  the error of a number from the meshes that gave it, each with the SIZE of its cells:\n\
    \x20            order, value for no cell size and uncertainty; four meshes or more are fitted, so\n\
    \x20            values that scatter are counted\n\
    volume       volume, integral, average and range of FIELD over the domain\n\
    wall         shear stress, y+, forces and heat flux on a wall patch\n\
    duct         Nusselt number and friction along a straight duct, against the correlations\n\
    tube-bank    Nusselt number and pressure drop of a bank of tubes, against the correlations\n\
    rotor        torque and power of what turns (constant/MRFProperties, constant/dynamicMeshDict or\n\
    \x20            a wall by itself), and the walls that take it\n\
    openings     flow, pressure and temperature at each inlet and outlet, and how well mixed\n\
    solid        the solid of a conjugate heat transfer case: its temperatures, and the heat\n\
    \x20            generated and the heat that leaves through its wall";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["new", rest @ ..] => new::run(rest),
        ["sketch", rest @ ..] => sketch::run(rest),
        ["study", rest @ ..] => study::run(rest),
        ["calc", rest @ ..] => calc::run(rest),
        ["nozzle", rest @ ..] => nozzle::run(rest),
        ["struct", rest @ ..] => structure::run(rest),
        ["solids", rest @ ..] => solid::run(rest),
        ["repair", rest @ ..] => repair::run(rest),
        ["check-mesh"] => check_mesh(Path::new(".")),
        ["check-mesh", case] => check_mesh(Path::new(case)),
        ["blockmesh"] => blockmesh(Path::new(".")),
        ["blockmesh", case] => blockmesh(Path::new(case)),
        ["gmshtofoam", "-keepOrientation", file] => {
            gmshtofoam(Path::new(file), Path::new("."), true)
        }
        ["gmshtofoam", "-keepOrientation", file, case] => {
            gmshtofoam(Path::new(file), Path::new(case), true)
        }
        ["gmshtofoam", file] => gmshtofoam(Path::new(file), Path::new("."), false),
        ["gmshtofoam", file, case] => gmshtofoam(Path::new(file), Path::new(case), false),
        ["workbench", "--export-csv", case, data, field, output] => export_saved_csv(
            Path::new(case),
            Path::new(data),
            Some(field),
            Path::new(output),
        ),
        ["workbench", "--export-table", case, data, output] => {
            export_saved_csv(Path::new(case), Path::new(data), None, Path::new(output))
        }
        ["workbench", "--verify-archive", file] => verify_archive(Path::new(file)),
        ["workbench", file] => workbench(Path::new(file)),
        ["fluenttofoam", rest @ ..] => {
            import("fluenttofoam", rest, vortia_mesh::fluent::from_bytes)
        }
        ["cgnstofoam", rest @ ..] => import("cgnstofoam", rest, vortia_mesh::cgns::cgns_to_foam),
        ["su2tofoam", rest @ ..] => import("su2tofoam", rest, |bytes, options| {
            vortia_mesh::su2::su2_to_foam(&String::from_utf8_lossy(bytes), options)
        }),
        ["foamtofluent", rest @ ..] => foamtofluent(rest),
        ["setfields"] => setfields(Path::new(".")),
        ["setfields", case] => setfields(Path::new(case)),
        ["mapfields", from] => mapfields(from, None, "."),
        ["mapfields", from, "-time", time] => mapfields(from, Some(time), "."),
        ["mapfields", from, case] => mapfields(from, None, case),
        ["mapfields", from, case, "-time", time] => mapfields(from, Some(time), case),
        ["solve"] => solve(Path::new(".")),
        ["solve", case] => solve(Path::new(case)),
        ["fields"] => fields(Path::new("."), None),
        ["fields", case] => fields(Path::new(case), None),
        ["fields", case, time] => fields(Path::new(case), Some(time)),
        ["-h" | "--help" | "help"] => {
            out!("{USAGE}");
            ExitCode::SUCCESS
        }
        other => post::run(other).unwrap_or_else(|| {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }),
    }
}

/// What every mesh-writing command says: the counts of what it wrote, or why it could not.
fn report_written_mesh(result: Result<vortia_foamfile::RawPolyMesh, String>) -> ExitCode {
    match result {
        Ok(mesh) => {
            out!(
                "Wrote {} points, {} faces ({} internal) and {} cells",
                mesh.points.len(),
                mesh.faces.len(),
                mesh.neighbour.len(),
                mesh.owner.iter().max().map_or(0, |m| m + 1)
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{}", shown(&e));
            ExitCode::FAILURE
        }
    }
}

fn gmshtofoam(file: &Path, case: &Path, keep_orientation: bool) -> ExitCode {
    let result = std::fs::read(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))
        .and_then(|bytes| {
            vortia_mesh::gmsh::gmsh_to_foam(&String::from_utf8_lossy(&bytes), keep_orientation)
                .map_err(|e| e.to_string())
        })
        .and_then(|mesh| {
            mesh.write_case(case)
                .map(|()| mesh)
                .map_err(|e| e.to_string())
        });
    report_written_mesh(result)
}

fn export_saved_csv(case: &Path, data: &Path, field: Option<&str>, output: &Path) -> ExitCode {
    use vortia_mesh::cff::{SavedFields, cff_to_foam};

    let result = (|| -> Result<(), String> {
        let saved = SavedFields::inspect(data).map_err(|e| e.to_string())?;
        let Some(field) = field else {
            return saved.export_table(case, output).map_err(|e| e.to_string());
        };
        let raw = cff_to_foam(case, vortia_mesh::fluent::Options::default())
            .map_err(|e| e.to_string())?;
        let cells = raw
            .owner
            .iter()
            .chain(&raw.neighbour)
            .max()
            .map_or(0, |m| m.saturating_add(1));
        drop(raw);
        saved
            .export_csv(case, field, cells, output)
            .map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Check archive readability independently of solver compatibility. Never run journals.
fn verify_archive(path: &Path) -> ExitCode {
    use vortia_mesh::workbench::{Kind, Project};
    let project = match Project::read(path) {
        Ok(p) => p,
        Err(e) => {
            fail!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut cases = Vec::new();
    let mut errors = 0;
    let mut meshes = 0;
    let mut datasets = 0;
    let mut scalars = 0;
    for file in project.fluent_files().filter(|f| f.kind != Kind::Data) {
        let options = vortia_mesh::fluent::Options::default();
        let read = if file.kind == Kind::Mesh {
            std::fs::read(&file.path)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    vortia_mesh::fluent::from_bytes(&b, options).map_err(|e| e.to_string())
                })
        } else {
            vortia_mesh::cff::cff_to_foam(&file.path, options).map_err(|e| e.to_string())
        };
        match read {
            Ok(raw) => {
                let cells = raw
                    .owner
                    .iter()
                    .chain(&raw.neighbour)
                    .max()
                    .map_or(0, |m| m.saturating_add(1));
                if cells == 0 {
                    fail!("empty mesh {:?}", file.path);
                    errors += 1;
                    continue;
                }
                out!("mesh {:?} cells={cells}", file.path);
                meshes += 1;
                if file.kind == Kind::Case {
                    cases.push((&file.path, cells));
                }
            }
            Err(e) => {
                fail!("cannot verify {:?} ({})", file.path, say(&e));
                errors += 1;
            }
        }
    }
    for file in project.fluent_files().filter(|f| f.kind == Kind::Data) {
        let result = (|| -> Result<usize, String> {
            let saved =
                vortia_mesh::cff::SavedFields::inspect(&file.path).map_err(|e| e.to_string())?;
            let mut candidates = cases.iter().filter(|(p, _)| saved.matches(p));
            let (case, cells) = candidates.next().ok_or("no readable matching case")?;
            if candidates.next().is_some() {
                return Err("ambiguous case".into());
            }
            for name in &saved.names {
                saved
                    .scalar(case, name, *cells)
                    .map_err(|e| format!("{name} {e}"))?;
            }
            out!(
                "data {:?} case={:?} scalar_fields={}",
                file.path,
                saved.case_name,
                saved.names.len()
            );
            Ok(saved.names.len())
        })();
        match result {
            Ok(count) => {
                datasets += 1;
                scalars += count;
            }
            Err(e) => {
                fail!("cannot verify {:?} ({})", file.path, say(&e));
                errors += 1;
            }
        }
    }
    if meshes == 0 || datasets == 0 {
        fail!("no readable mesh and data pair");
        errors += 1;
    }
    out!("meshes={meshes} data_files={datasets} scalar_fields={scalars} errors={errors}");
    out!(
        "Read-only check of first-phase single-part cell scalars. Geometry provenance, solver settings and convergence are unverified."
    );
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

/// Inspect the index without loading any mesh, settings or field data.
fn workbench(path: &Path) -> ExitCode {
    let project = match vortia_mesh::workbench::Project::read(path) {
        Ok(p) => p,
        Err(e) => {
            fail!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut missing = 0;
    for file in project.fluent_files() {
        let state = if file.exists() {
            "present"
        } else {
            missing += 1;
            "missing"
        };
        out!("{state} {:?} {:?}", file.kind, file.path);
    }
    let Some(file) = project.fluent_file() else {
        fail!("{}", project.missing());
        return ExitCode::FAILURE;
    };
    out!("Default mesh source: {:?}", file.path);
    if let Some(data) = project.results() {
        out!("Data candidate by name only: {:?}", data.path);
    } else {
        out!("No unique data candidate for this selection.");
    }
    out!("Index only. Settings and fields unverified. Missing Fluent references: {missing}");
    if missing == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

/// `fluenttofoam` and `cgnstofoam`: the same options, a different reader.
fn import(
    name: &str,
    args: &[&str],
    convert: fn(
        &[u8],
        vortia_mesh::fluent::Options,
    ) -> vortia_mesh::Result<vortia_foamfile::RawPolyMesh>,
) -> ExitCode {
    let mut options = vortia_mesh::fluent::Options::default();
    let mut files = Vec::new();
    let mut wedge = None;
    let mut it = args.iter();
    while let Some(&arg) = it.next() {
        let value =
            |it: &mut std::slice::Iter<'_, &str>| it.next().and_then(|v| v.parse::<f64>().ok());
        match arg {
            "-wedge" => match value(&mut it) {
                Some(v) => wedge = Some(v),
                None => return usage_error("-wedge needs an angle in degrees"),
            },
            "-scale" => match value(&mut it) {
                Some(v) => options.scale = v,
                None => return usage_error("-scale needs a number"),
            },
            "-2D" => match value(&mut it) {
                Some(v) => options.thickness = Some(v),
                None => return usage_error("-2D needs a number"),
            },
            "-writeZones" => options.write_zones = true,
            other => files.push(other),
        }
    }
    let (file, case) = match files.as_slice() {
        [file] => (*file, "."),
        [file, case] => (*file, *case),
        _ => return usage_error(&format!("{name} takes a file and, optionally, a case")),
    };
    let lower = file.to_ascii_lowercase();
    let result = if name == "fluenttofoam" && lower.ends_with(".dat.h5") {
        Err("a .dat.h5 contains results; choose its .cas.h5 for the mesh".to_owned())
    } else if name == "fluenttofoam" && (lower.ends_with(".cas.h5") || lower.ends_with(".msh.h5")) {
        vortia_mesh::cff::cff_to_foam(Path::new(file), options).map_err(|e| e.to_string())
    } else {
        std::fs::read(file)
            .map_err(|e| format!("cannot read {file}: {e}"))
            .and_then(|bytes| convert(&bytes, options).map_err(|e| e.to_string()))
    }
    .and_then(|mesh| match wedge {
        Some(angle) => vortia_mesh::wedge::to_wedge(&mesh, angle).map_err(|e| e.to_string()),
        None => Ok(mesh),
    })
    .and_then(|mesh| {
        mesh.write_case(Path::new(case))
            .map(|()| mesh)
            .map_err(|e| e.to_string())
    });
    report_written_mesh(result)
}

/// `foamtofluent`: a case's mesh as a Fluent `.msh` file.
fn foamtofluent(args: &[&str]) -> ExitCode {
    let mut options = vortia_mesh::fluent_write::WriteOptions::default();
    let mut files = Vec::new();
    let mut it = args.iter();
    while let Some(&arg) = it.next() {
        if arg == "-type" {
            match it.next().and_then(|v| v.split_once('=')) {
                Some((patch, kind)) => options
                    .boundary_types
                    .push((patch.to_owned(), kind.to_owned())),
                None => return usage_error("-type needs PATCH=TYPE"),
            }
        } else {
            files.push(arg);
        }
    }
    let (file, case) = match files.as_slice() {
        [file] => (*file, "."),
        [file, case] => (*file, *case),
        _ => return usage_error("foamtofluent takes a file and, optionally, a case"),
    };
    let result = vortia_foamfile::RawPolyMesh::read_case(case)
        .map_err(|e| e.to_string())
        .and_then(|mesh| {
            vortia_mesh::fluent_write::foam_to_fluent(&mesh, &options).map_err(|e| e.to_string())
        })
        .and_then(|written| {
            std::fs::write(file, &written.text)
                .map(|()| written)
                .map_err(|e| format!("cannot write {file}: {e}"))
        });
    match result {
        Ok(written) => {
            for warning in &written.warnings {
                fail!("{}", shown(warning));
            }
            out!("Wrote {file}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{}", shown(&e));
            ExitCode::FAILURE
        }
    }
}

/// The message in Spanish when the terminal speaks it; English as it was found otherwise.
fn say(message: &str) -> String {
    if vortia_lang::environment_is_spanish() {
        vortia_lang::spanish(message)
    } else {
        message.to_owned()
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("vortia: {}\n{USAGE}", say(message));
    ExitCode::from(2)
}

fn blockmesh(case: &Path) -> ExitCode {
    let result = FoamFile::open(case.join("system").join("blockMeshDict"))
        .and_then(|f| f.dictionary())
        .map_err(|e| e.to_string())
        .and_then(|(_, dict)| vortia_mesh::blockmesh::block_mesh(&dict).map_err(|e| e.to_string()))
        .and_then(|mesh| {
            mesh.write_case(case)
                .map(|()| mesh)
                .map_err(|e| e.to_string())
        });
    report_written_mesh(result)
}

fn check_mesh(case: &Path) -> ExitCode {
    let mesh = match PolyMesh::read_case(case) {
        Ok(m) => m,
        Err(e) => {
            fail!("{}", shown(&e.to_string()));
            return ExitCode::FAILURE;
        }
    };
    let geo = MeshGeometry::compute(&mesh);
    let r = check(&mesh, &geo);

    out!("Mesh stats");
    out!("    points:           {}", r.n_points);
    out!("    faces:            {}", r.n_faces);
    out!("    internal faces:   {}", r.n_internal_faces);
    out!("    cells:            {}", r.n_cells);
    out!();
    out!("Patches");
    for p in mesh.patches() {
        out!(
            "    {:<20} {:<14} {:>8} faces",
            shown(&p.name),
            shown(p.kind.name()),
            p.size
        );
    }
    out!();
    out!("Geometry");
    let b = r.bounds;
    out!(
        "    bounding box:     ({} {} {}) ({} {} {})",
        b.min.x,
        b.min.y,
        b.min.z,
        b.max.x,
        b.max.y,
        b.max.z
    );
    out!("    total volume:     {:e}", r.total_volume);
    print_stat("cell volume", r.volume.as_ref());
    print_stat("face area", r.face_area.as_ref());
    print_stat("non-orthogonality", r.non_orthogonality.as_ref());
    print_stat("skewness", r.skewness.as_ref());
    out!("    unused points:    {}", r.unused_points);
    out!(
        "    thresholds:       non-orthogonality {NON_ORTH_THRESHOLD}°, skewness {SKEW_THRESHOLD}"
    );
    out!();

    let failed = r.failed_checks();
    if failed.is_empty() {
        out!("Mesh OK.");
        ExitCode::SUCCESS
    } else {
        out!("Failed {} mesh checks:", failed.len());
        for f in failed {
            out!("    {f}");
        }
        ExitCode::FAILURE
    }
}

fn print_stat(name: &str, s: Option<&Stat>) {
    match s {
        Some(s) => out!(
            "    {:<18}min {:e}  max {:e}  mean {:e}",
            format!("{name}:"),
            s.min,
            s.max,
            s.mean
        ),
        None => out!("    {:<18}none", format!("{name}:")),
    }
}

fn fields(case: &Path, time: Option<&str>) -> ExitCode {
    let mesh = match PolyMesh::read_case(case) {
        Ok(m) => m,
        Err(e) => {
            fail!("{}", shown(&e.to_string()));
            return ExitCode::FAILURE;
        }
    };
    let time = match time {
        Some(t) => t.to_owned(),
        None => match vortia_fields::latest(case) {
            Ok(Some(t)) => t.name,
            Ok(None) => {
                fail!("{} has no time directories", case.display());
                return ExitCode::FAILURE;
            }
            Err(e) => {
                fail!("{}", shown(&e.to_string()));
                return ExitCode::FAILURE;
            }
        },
    };
    let dir = case.join(&time);
    let mut entries: Vec<_> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect(),
        Err(e) => {
            fail!("{}: {e}", shown(&dir.display().to_string()));
            return ExitCode::FAILURE;
        }
    };
    entries.sort();
    out!("Time {}", shown(&time));
    let mut failed = false;
    for path in entries {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = shown(name.strip_suffix(".gz").unwrap_or(&name));
        // A file without a header is not a field; one whose header does
        // not read is a field that was not checked, which is a failure.
        let class = match FoamFile::open(&path).and_then(|f| f.tokens().map(|(h, _)| h)) {
            Ok(header) => header.map(|h| h.class).unwrap_or_default(),
            Err(e) => {
                failed = true;
                out!("    {name:<12} error: {}", shown(&e.to_string()));
                continue;
            }
        };
        let line = match class.as_str() {
            "volScalarField" | "surfaceScalarField" => summary::<f64>(&path, &mesh, |v| v),
            "volVectorField" => summary::<Vec3>(&path, &mesh, Vec3::norm),
            _ => continue,
        };
        match line {
            Ok(text) => out!("    {name:<12} {class:<20} {text}"),
            Err(e) => {
                failed = true;
                out!(
                    "    {name:<12} {class:<20} error: {}",
                    shown(&e.to_string())
                );
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The range of a field's internal values; vectors by magnitude.
fn summary<T: FieldValue>(
    path: &Path,
    mesh: &PolyMesh,
    size: impl Fn(T) -> f64,
) -> Result<String, String> {
    let field = Field::<T>::read(path).map_err(|e| e.to_string())?;
    field.check_against(mesh).map_err(|e| e.to_string())?;
    let values = field
        .internal
        .expand(field.internal_len(mesh))
        .ok_or("internal values do not fit the mesh")?;
    let Some(stat) = Stat::of(values.into_iter().map(size)) else {
        return Ok("no values".into());
    };
    Ok(format!(
        "min {:e}  max {:e}  mean {:e}",
        stat.min, stat.max, stat.mean
    ))
}

fn solve(case: &Path) -> ExitCode {
    let result = vortia_solvers::Case::open(case).and_then(|c| {
        let mut out = std::io::stdout().lock();
        // A closed pipe (`| head`) is not a reason to stop the run.
        vortia_solvers::run(&c, |line| {
            let _ = out.write_all(shown_line(line).as_bytes());
        })
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            fail!("{}", shown(&e.to_string()));
            ExitCode::FAILURE
        }
    }
}

fn setfields(case: &Path) -> ExitCode {
    let mut out = std::io::stdout().lock();
    match vortia_solvers::set_fields::run(case, |line| {
        let _ = out.write_all(shown_line(line).as_bytes());
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            fail!("{}", shown(&e.to_string()));
            ExitCode::FAILURE
        }
    }
}

fn mapfields(from: &str, time: Option<&str>, case: &str) -> ExitCode {
    match vortia_post::carry(Path::new(from), time, Path::new(case)) {
        Ok(done) => {
            let mut lines = vec![format!(
                "{case} starts at {} from {from} at {}: {} in {} cells",
                done.into,
                done.from,
                done.fields.join(", "),
                done.cells
            )];
            if done.outside > 0 {
                lines.push(format!(
                    "{} of them are outside the other mesh, and take what its nearest cell has",
                    done.outside
                ));
            }
            let text: String = lines.iter().map(|l| format!("{}\n", shown(l))).collect();
            let _ = std::io::stdout().lock().write_all(text.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{}", shown(&e.to_string()));
            ExitCode::FAILURE
        }
    }
}

/// Case-derived text with control characters escaped, newlines included, so
/// a crafted case cannot drive the terminal or print a fake "Mesh OK." line.
fn shown(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let escaped: Vec<char> = if c.is_control() {
                c.escape_default().collect()
            } else {
                vec![c]
            };
            escaped
        })
        .collect()
}

/// A solver log line: escaped like [`shown`], keeping the newlines the
/// solver put around it (`Time = 1\n\n`, `\nSIMPLE solution converged…`).
fn shown_line(line: &str) -> String {
    let body = line.trim_matches('\n');
    let lead = line.len() - line.trim_start_matches('\n').len();
    let trail = line.len() - line.trim_end_matches('\n').len();
    if body.is_empty() {
        return "\n".repeat(line.len());
    }
    format!("{}{}{}", "\n".repeat(lead), shown(body), "\n".repeat(trail))
}

#[cfg(test)]
mod tests {
    use super::{shown, shown_line};

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(shown("inlet"), "inlet");
        assert_eq!(shown("a\u{1b}[2Jb"), "a\\u{1b}[2Jb");
        // A newline in a patch type must not start a line of its own.
        assert_eq!(shown("wall\nMesh OK."), "wall\\nMesh OK.");
        assert_eq!(shown_line("Time = 1\n"), "Time = 1\n");
        assert_eq!(shown_line("a\nMesh OK.\n"), "a\\nMesh OK.\n");
        assert_eq!(shown_line("Time = 1\n\n"), "Time = 1\n\n");
        assert_eq!(shown_line("\nEnd\n"), "\nEnd\n");
    }
}
