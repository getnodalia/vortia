//! `vortia new`: starts a case, as the app's Home "New" does.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use vortia_cases::{
    Airfoil, Cavity, Channel, Duct, DuctSection, Enclosure, Geometry, Impeller, Inside, Jet,
    Nozzle, NozzleKind, Plate, Profile, StirredTank, TransonicAirfoil, TubeArrangement, TubeBank,
};
use vortia_mesh::elbow::MixingElbow;

/// `vortia new KIND DIR [NAME=VALUE...]`.
pub fn run(args: &[&str]) -> ExitCode {
    if let ["sketch", dir, file, settings @ ..] = args {
        return from_sketch(dir, file, settings);
    }
    if let ["region", dir, file, settings @ ..] = args {
        return from_region(dir, file, settings);
    }
    if let ["fluent", dir, case, rest @ ..] = args {
        return from_fluent(dir, case, rest);
    }
    if let ["body", dir, file, settings @ ..] = args {
        return from_body(dir, file, settings);
    }
    if let ["inside", dir, file, settings @ ..] = args {
        return from_inside(dir, file, settings);
    }
    if let ["section", dir, file, settings @ ..] = args {
        return from_section(dir, file, settings);
    }
    let [kind, dir, settings @ ..] = args else {
        fail!(
            "new needs a kind (channel, heated-pipe, heated-channel, tube-bank, tube-bank-inline, stirred-tank, impeller, elbow, cavity, enclosure, plate, plate-turbulent, airfoil, airfoil-compressible, nozzle, nozzle-wedge or jet) and a folder"
        );
        return ExitCode::from(2);
    };
    let geometry = match geometry(kind, settings) {
        Ok(g) => g,
        Err(message) => {
            fail!("{message}");
            return ExitCode::from(2);
        }
    };
    match vortia_cases::create(Path::new(dir), &geometry) {
        Ok(made) => {
            let _ = std::io::Write::write_fmt(
                &mut std::io::stdout(),
                format_args!(
                    "Wrote {} ({} cells, {} points) to {dir}; run it with `vortia solve {dir}` ({})\n",
                    geometry.title().to_lowercase(),
                    made.cells,
                    made.points,
                    made.application
                ),
            );
            note_convection(dir, &geometry);
            note_duct(dir, &geometry);
            note_tube_bank(dir, &geometry);
            note_stirred_tank(dir, &geometry);
            note_impeller(dir, &geometry);
            if let Geometry::Inside(part) = &geometry {
                note_inside(dir, part, &made);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn geometry(kind: &str, settings: &[&str]) -> Result<Geometry, String> {
    let mut geometry = match kind {
        "channel" => Geometry::Channel(Channel::default()),
        "cavity" => Geometry::Cavity(Cavity::default()),
        "enclosure" => Geometry::Enclosure(Enclosure::default()),
        "heated-pipe" => Geometry::Duct(Duct::new(DuctSection::Pipe)),
        "heated-channel" => Geometry::Duct(Duct::new(DuctSection::Channel)),
        "tube-bank" => Geometry::TubeBank(TubeBank::new(TubeArrangement::Staggered)),
        "tube-bank-inline" => Geometry::TubeBank(TubeBank::new(TubeArrangement::InLine)),
        "stirred-tank" => Geometry::StirredTank(StirredTank::default()),
        "impeller" => Geometry::Impeller(Impeller::default()),
        "plate" => Geometry::Plate(Plate::default()),
        "plate-turbulent" => Geometry::Plate(Plate::turbulent()),
        "nozzle" => Geometry::Nozzle(Nozzle::new(NozzleKind::Planar)),
        "nozzle-wedge" => Geometry::Nozzle(Nozzle::new(NozzleKind::Axisymmetric)),
        "jet" => Geometry::Jet(Jet::default()),
        "airfoil" => Geometry::Airfoil(Airfoil::default()),
        "airfoil-compressible" => Geometry::TransonicAirfoil(TransonicAirfoil::default()),
        "elbow" => {
            // Its sizes make the surface, so they come before anything is said of its pieces.
            let mut sizes = MixingElbow::default();
            let mut rest = Vec::new();
            for setting in settings {
                let (name, value) = number_setting(setting)?;
                if !sizes.set(name, value) {
                    rest.push(*setting);
                }
            }
            let mut elbow = Inside::elbow(&sizes).map_err(|e| e.to_string())?;
            for setting in rest {
                let (name, value) = number_setting(setting)?;
                elbow.set(name, value).map_err(|e| e.to_string())?;
            }
            return Ok(Geometry::Inside(elbow));
        }
        other => {
            return Err(format!(
                "'{other}' is not a kind of case: channel, heated-pipe, heated-channel, tube-bank, tube-bank-inline, stirred-tank, impeller, elbow, cavity, enclosure, plate, plate-turbulent, airfoil, airfoil-compressible, nozzle, nozzle-wedge or jet"
            ));
        }
    };
    for setting in settings {
        if let Some(file) = setting.strip_prefix("profile=") {
            let foil = match &mut geometry {
                Geometry::Airfoil(a) => a,
                Geometry::TransonicAirfoil(a) => &mut a.foil,
                _ => return Err("only an airfoil has a profile".into()),
            };
            let profile = match file {
                "rae2822" => Profile::rae_2822(),
                file => Profile::read(Path::new(file)),
            };
            foil.profile = Some(profile.map_err(|e| e.to_string())?);
            continue;
        }
        let (name, number) = number_setting(setting)?;
        match &mut geometry {
            Geometry::Channel(c) => c.set(name, number),
            Geometry::Cavity(c) => c.set(name, number),
            Geometry::Plate(p) => p.set(name, number),
            Geometry::Nozzle(n) => n.set(name, number),
            Geometry::Jet(j) => j.set(name, number),
            Geometry::Drawn(d) => d.set(name, number),
            Geometry::Airfoil(a) => a.set(name, number),
            Geometry::TransonicAirfoil(a) => a.set(name, number),
            Geometry::Body(b) => b.set(name, number),
            Geometry::Revolved(r) => r.set(name, number),
            Geometry::Enclosure(e) => e.set(name, number),
            Geometry::Duct(d) => d.set(name, number),
            Geometry::TubeBank(b) => b.set(name, number),
            Geometry::StirredTank(t) => t.set(name, number),
            Geometry::Impeller(i) => i.set(name, number),
            Geometry::Inside(i) => i.set(name, number),
        }
        .map_err(|e| e.to_string())?;
    }
    Ok(geometry)
}

/// `vortia new sketch DIR FILE [planar|axisymmetric] [segments=N] [NAME=VALUE...]`: a case whose
/// wall is the profile of a sketch file.
fn from_sketch(dir: &str, file: &str, settings: &[&str]) -> ExitCode {
    let build = || -> Result<Nozzle, String> {
        let mut sketch = vortia_sketch::Sketch::open(Path::new(file)).map_err(|e| e.to_string())?;
        sketch.solve().map_err(|e| e.to_string())?;
        let mut kind = NozzleKind::Planar;
        let mut segments = 60;
        let mut rest = Vec::new();
        for setting in settings {
            match *setting {
                "planar" => kind = NozzleKind::Planar,
                "axisymmetric" => kind = NozzleKind::Axisymmetric,
                other => match other.strip_prefix("segments=") {
                    Some(n) => {
                        segments = n
                            .parse()
                            .map_err(|_| format!("'{n}' in '{other}' is not a whole number"))?;
                    }
                    None => rest.push(other),
                },
            }
        }
        let mut nozzle = Nozzle::from_sketch(kind, &sketch, segments).map_err(|e| e.to_string())?;
        for setting in rest {
            let (name, value) = setting
                .split_once('=')
                .ok_or_else(|| format!("'{setting}' is not NAME=VALUE"))?;
            let number: f64 = value
                .parse()
                .map_err(|_| format!("'{value}' in '{setting}' is not a number"))?;
            nozzle.set(name, number).map_err(|e| e.to_string())?;
        }
        Ok(nozzle)
    };
    let nozzle = match build() {
        Ok(n) => n,
        Err(message) => {
            fail!("{message}");
            return ExitCode::from(2);
        }
    };
    match vortia_cases::create(Path::new(dir), &Geometry::Nozzle(nozzle)) {
        Ok(made) => {
            let _ = std::io::Write::write_fmt(
                &mut std::io::stdout(),
                format_args!(
                    "Wrote the sketched duct ({} cells, {} points) to {dir}; run it with `vortia solve {dir}` ({})\n",
                    made.cells, made.points, made.application
                ),
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn is_dxf(file: &str) -> bool {
    Path::new(file)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dxf"))
}

fn number_setting(setting: &str) -> Result<(&str, f64), String> {
    let (name, value) = setting
        .split_once('=')
        .ok_or_else(|| format!("'{setting}' is not NAME=VALUE"))?;
    let number: f64 = value
        .parse()
        .map_err(|_| format!("'{value}' in '{setting}' is not a number"))?;
    Ok((name, number))
}

/// `physics=laminar|potential|rans`: what a drawn region is solved with. True when `setting` was one.
fn physics_setting(drawn: &mut vortia_cases::Drawn, setting: &str) -> Result<bool, String> {
    let Some(word) = setting.strip_prefix("physics=") else {
        return Ok(false);
    };
    drawn.physics = vortia_cases::Physics::from_word(word)
        .ok_or_else(|| format!("physics '{word}' is not one of laminar, potential, rans, or convection for `vortia new region`"))?;
    Ok(true)
}

/// `vortia new region DIR FILE.sketch|.dxf [NAME=VALUE...]`: a case whose region is the closed
/// outline of a sketch file or a DXF drawing, its edges (a DXF's layers) named `inlet`, `outlet`,
/// `symmetry` or anything else for a wall. A DXF without a unit is read as millimetres; `scale=F`
/// multiplies its lengths.
fn from_region(dir: &str, file: &str, settings: &[&str]) -> ExitCode {
    let build = || -> Result<Geometry, String> {
        let sketch = if is_dxf(file) {
            let mut drawing = vortia_cad::dxf::read(Path::new(file)).map_err(|e| e.to_string())?;
            for setting in settings {
                if let Some(value) = setting.strip_prefix("scale=") {
                    let (_, number) = number_setting(setting)
                        .map_err(|_| format!("'{value}' in '{setting}' is not a number"))?;
                    drawing.scale(number).map_err(|e| e.to_string())?;
                }
            }
            let sketch = drawing.sketch().map_err(|e| e.to_string())?;
            for note in &drawing.notes {
                fail!("{note}");
            }
            sketch
        } else {
            let mut sketch =
                vortia_sketch::Sketch::open(Path::new(file)).map_err(|e| e.to_string())?;
            sketch.solve().map_err(|e| e.to_string())?;
            sketch
        };
        let rest = settings
            .iter()
            .filter(|s| !(is_dxf(file) && s.starts_with("scale=")));
        // An edge named `axis` makes the drawing the half section of a body of revolution.
        if vortia_cases::Revolved::is_axisymmetric(&sketch) {
            let mut revolved = vortia_cases::Revolved {
                sketch,
                ..Default::default()
            };
            for setting in rest {
                if let Some((name, word)) = setting.split_once('=')
                    && revolved.set_word(name, word).map_err(|e| e.to_string())?
                {
                    continue;
                }
                let (name, number) = number_setting(setting)?;
                revolved.set(name, number).map_err(|e| e.to_string())?;
            }
            if revolved.quasi_one_d().is_ok_and(|theory| !theory.choked) {
                fail!(
                    "this nozzle does not choke; vortiaCentralFoam loses too much pressure in \
                     so slow a flow and its mass flow comes out low, so do not rely on it"
                );
            }
            return Ok(Geometry::Revolved(revolved));
        }
        // A closed room that a hot and a cold wall set in motion.
        if settings.contains(&"physics=convection") {
            let mut enclosure = Enclosure::drawn(sketch);
            for setting in rest.filter(|s| **s != "physics=convection") {
                let (name, number) = number_setting(setting)?;
                enclosure.set(name, number).map_err(|e| e.to_string())?;
            }
            return Ok(Geometry::Enclosure(enclosure));
        }
        let mut drawn = vortia_cases::Drawn {
            sketch,
            ..Default::default()
        };
        for setting in rest {
            if physics_setting(&mut drawn, setting)? {
                continue;
            }
            let (name, number) = number_setting(setting)?;
            drawn.set(name, number).map_err(|e| e.to_string())?;
        }
        Ok(Geometry::Drawn(drawn))
    };
    let geometry = match build() {
        Ok(g) => g,
        Err(message) => {
            fail!("{message}");
            return ExitCode::from(2);
        }
    };
    match vortia_cases::create(Path::new(dir), &geometry) {
        Ok(made) => {
            let what = match geometry {
                Geometry::Revolved(_) => "the axisymmetric region",
                Geometry::Enclosure(_) => "the closed room",
                _ => "the drawn region",
            };
            let _ = std::io::Write::write_fmt(
                &mut std::io::stdout(),
                format_args!(
                    "Wrote {what} ({} cells, {} points) to {dir}; run it with `vortia solve {dir}` ({})\n",
                    made.cells, made.points, made.application
                ),
            );
            note_finer_curve(&geometry);
            note_convection(dir, &geometry);
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Says how strong the convection of a closed room is, where its heat is read, and when the
/// equations or the steady solver are asked for more than they hold for.
fn note_convection(dir: &str, geometry: &Geometry) {
    let Geometry::Enclosure(room) = geometry else {
        return;
    };
    if let Ok(rayleigh) = room.rayleigh() {
        out!(
            "Rayleigh number on the height: {rayleigh:.3e}. Once solved, `vortia wall {dir} hot` \
             gives the heat the hot wall puts in"
        );
        if room.may_not_settle() {
            fail!(
                "at so high a Rayleigh number the run may not converge, and the real flow may be \
                 neither steady nor laminar: thin cells at the walls help"
            );
        }
    }
    if room.density_change() > 0.1 {
        fail!(
            "the density changes by {:.0} % between the walls and the equations take it as nearly \
             constant (Boussinesq): with more than about 10 % the result is not to be relied on",
            100.0 * room.density_change()
        );
    }
}

/// Says how a heated duct is modelled, where its heat transfer is read, and when it is in between
/// laminar and turbulent, where neither model is right.
fn note_duct(dir: &str, geometry: &Geometry) {
    let Geometry::Duct(duct) = geometry else {
        return;
    };
    let reynolds = duct.reynolds();
    let model = if duct.is_laminar() {
        "laminar"
    } else {
        "turbulent, k-omega SST"
    };
    out!(
        "Reynolds number: {reynolds:.3e} ({model}). Once solved, `vortia duct {dir} wall` gives \
         the Nusselt number and the friction along it"
    );
    if (2300.0..1.0e4).contains(&reynolds) {
        fail!(
            "below a Reynolds number of about 10000 a duct is not fully turbulent: expect a larger \
             error in its heat transfer"
        );
    }
    if !duct.is_laminar() && duct.y_plus > 5.0 && duct.y_plus < 30.0 {
        fail!(
            "between y-plus=5 and y-plus=30 neither the mesh nor the wall functions follow the layer \
             at the wall: the heat and the friction can read 20 % low; use y-plus=1, or 30 or more"
        );
    }
}

/// Says which part of a turn is solved, or that one would do for all of them.
fn note_part(times: usize, parts: usize) {
    if times > 1 {
        out!("One part of {times} is solved: the flow repeats in the others");
    } else if parts > 1 {
        out!(
            "The flow repeats {parts} times in a turn: passage=1 solves one of them, in less time"
        );
    }
}

/// The model of a stirred tank, and what a section leaves out.
fn note_stirred_tank(dir: &str, geometry: &Geometry) {
    let Geometry::StirredTank(tank) = geometry else {
        return;
    };
    let model = if tank.is_laminar() {
        "laminar"
    } else {
        "turbulent"
    };
    if let Some(moving) = tank.moving {
        out!(
            "Reynolds number of the rotor: {:.3e} ({model}). The blades go past the baffles for {} \
             turns, which takes some minutes in a section and a few for each turn in 3D. Once \
             solved, `vortia rotor {dir}` gives the torque of the last turn. To need two or three \
             turns only, solve the same tank without moving=1 and start from it: \
             `vortia mapfields STEADY {dir}`",
            tank.reynolds(),
            moving.revolutions
        );
        return;
    }
    note_part(tank.times(), tank.repeats());
    if tank.whole.is_some() {
        out!(
            "Reynolds number of the rotor: {:.3e} ({model}). Once solved, which takes some minutes, \
             `vortia rotor {dir}` gives its torque, its power and its power and flow numbers",
            tank.reynolds()
        );
        return;
    }
    out!(
        "Reynolds number of the rotor: {:.3e} ({model}). Once solved, `vortia rotor {dir}` gives \
         its torque and its power for each metre of blade. A section leaves out what a real \
         impeller draws in from above and below, so its power is not that of a whole one",
        tank.reynolds()
    );
}

/// How fast the edge of a wheel goes, and what a calculation of it leaves out.
fn note_impeller(dir: &str, geometry: &Geometry) {
    let Geometry::Impeller(wheel) = geometry else {
        return;
    };
    let time = if wheel.whole && !wheel.passage {
        ", which takes some minutes"
    } else {
        ""
    };
    let parts = if wheel.casing.is_some() {
        1
    } else {
        wheel.blades
    };
    note_part(wheel.times(), parts);
    out!(
        "The edge of the wheel goes at {:.2} m/s. Once solved{time}, `vortia rotor {dir}` gives its \
         torque, its head and its efficiency, without what leaks back past the wheel or rubs on \
         the outside of its discs",
        wheel.tip_speed()
    );
    if !wheel.whole {
        out!(
            "It is a section one cell high, without the friction of the discs: whole=1 solves the \
             space between them"
        );
    }
}

/// Says how a bank of tubes is modelled, where its heat transfer is read, and when its results
/// are known to be off.
fn note_tube_bank(dir: &str, geometry: &Geometry) {
    let Geometry::TubeBank(bank) = geometry else {
        return;
    };
    let reynolds = bank.reynolds();
    let model = if bank.is_laminar() {
        "laminar"
    } else {
        "turbulent, k-omega SST"
    };
    out!(
        "Reynolds number between the tubes: {reynolds:.3e} ({model}). Once solved, \
         `vortia tube-bank {dir}` gives the Nusselt number and the pressure drop of a row"
    );
    if let Some(duration) = bank.duration() {
        out!(
            "It follows {duration:.4} s of the flow and averages what comes after the first \
             {:.4} s, which can take many minutes",
            vortia_cases::TUBE_BANK_START * duration
        );
    } else if bank.arrangement == TubeArrangement::InLine {
        fail!(
            "a steady flow runs straight between tubes in line: the heat and the pressure drop can \
             read half of what is measured; unsteady=1 follows the flow in time instead"
        );
    }
    if bank.duration().is_some()
        && bank.arrangement == TubeArrangement::InLine
        && reynolds > vortia_post::IN_LINE_IN_TIME
    {
        fail!(
            "tubes in line above a Reynolds number of about 50 000: even followed in time, the heat \
             can read a third low and the pressure drop half of what is measured"
        );
    }
    if !bank.is_laminar() && bank.y_plus > 5.0 {
        fail!(
            "wall functions do not find well where the flow leaves a round tube: the heat can read \
             40 % low and the pressure drop 40 % high; use y-plus=1"
        );
    }
}

/// `vortia new inside DIR FILE [scale=F] [repair=1] [solid=1 [passage=N]]
/// [PIECE=inlet|outlet|symmetry|wall]... [NAME=VALUE...]`: the flow inside a closed surface with
/// named pieces, or in the space inside a solid part.
fn from_inside(dir: &str, file: &str, settings: &[&str]) -> ExitCode {
    let build = || -> Result<Inside, String> {
        let mut surface = vortia_cad::load(Path::new(file)).map_err(|e| e.to_string())?;
        let (mut solid, mut passage, mut edge) = (false, 1, None);
        let mut rest = Vec::new();
        for setting in settings {
            let (name, value) = setting
                .split_once('=')
                .ok_or_else(|| format!("'{setting}' is not NAME=VALUE"))?;
            match name {
                // The unit of the file: 0.001 for millimetres.
                "scale" => surface
                    .scale(number_setting(setting)?.1)
                    .map_err(|e| e.to_string())?,
                "split" => edge = Some(number_setting(setting)?.1),
                "solid" => solid = number_setting(setting)?.1 != 0.0,
                "passage" => {
                    solid = true;
                    passage = value
                        .parse()
                        .map_err(|_| format!("'{setting}' is not a whole number"))?;
                }
                "repair" => {
                    if number_setting(setting)?.1 == 0.0 {
                        continue;
                    }
                    let (mended, report) = vortia_mesh::repair::repair(
                        &surface,
                        vortia_mesh::repair::Options::default(),
                    )
                    .map_err(|e| e.to_string())?;
                    for line in report.describe() {
                        out!("repair: {line}");
                    }
                    surface = mended;
                }
                _ => rest.push((name, value, setting)),
            }
        }
        let mut part = if solid {
            let edge = edge.unwrap_or(vortia_cases::PIECE_EDGE);
            let (part, passages) =
                Inside::of_solid(&surface, passage, edge).map_err(|e| e.to_string())?;
            note_passages(&passages, passage);
            part
        } else {
            Inside::new(match edge {
                Some(degrees) => surface.split_at_edges(degrees),
                None => surface.clone(),
            })
        };
        // `lid=wall` says what a piece is, and the rest are numbers.
        let (pieces, numbers): (Vec<_>, Vec<_>) = rest
            .into_iter()
            .partition(|(name, ..)| part.surface.parts.iter().any(|p| p.name == *name));
        for (name, what, _) in pieces {
            part.set_piece(name, what).map_err(|e| e.to_string())?;
        }
        for (_, _, setting) in numbers {
            let (name, number) = number_setting(setting)?;
            part.set(name, number).map_err(|e| e.to_string())?;
        }
        if let Err(e) = part.openings() {
            list_pieces(&part);
            if !solid && Inside::of_solid(&surface, 1, vortia_cases::PIECE_EDGE).is_ok() {
                fail!(
                    "if the file is the solid part and not the space inside it, add solid=1: \
                     Vortia finds the space and its openings"
                );
            }
            return Err(e.to_string());
        }
        Ok(part)
    };
    let part = match build() {
        Ok(p) => p,
        Err(message) => {
            fail!("{message}");
            return ExitCode::from(2);
        }
    };
    match vortia_cases::create(Path::new(dir), &Geometry::Inside(part.clone())) {
        Ok(made) => {
            out!(
                "Wrote the inside of the part ({} cells, {} points) to {dir}; run it with \
                 `vortia solve {dir}` ({})",
                made.cells,
                made.points,
                made.application
            );
            note_inside(dir, &part, &made);
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Says which space of a solid was taken, and what was left out.
fn note_passages(passages: &vortia_cases::Passages, taken: usize) {
    const MOST: usize = 20;
    out!("The space inside the part:");
    for (n, (volume, openings)) in passages.found.iter().enumerate().take(MOST) {
        let chosen = if n + 1 == taken {
            ", the one taken"
        } else {
            ""
        };
        out!(
            "    passage {}: {volume:.4e} m3, {openings} openings{chosen}",
            n + 1
        );
    }
    if passages.found.len() > MOST {
        out!("    and {} smaller ones", passages.found.len() - MOST);
    }
    if passages.not_flat > 0 {
        fail!(
            "{} holes come out through a face that is not flat, and their passages are left out",
            passages.not_flat
        );
    }
}

/// The pieces of a part, the widest first, to tell which are the inlets and outlets.
fn list_pieces(part: &Inside) {
    const MOST: usize = 40;
    let mut pieces: Vec<_> = part
        .surface
        .parts
        .iter()
        .zip(part.surface.part_places())
        .collect();
    pieces.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    out!("The pieces of the surface:");
    for (piece, (area, [x, y, z])) in pieces.iter().take(MOST) {
        out!(
            "    {}: {area:.4e} m2, its middle at ({x:.4}, {y:.4}, {z:.4}) m",
            piece.name
        );
    }
    if pieces.len() > MOST {
        out!("    and {} smaller ones", pieces.len() - MOST);
    }
}

/// Says what goes through each opening of a part, how the flow is modelled, where its results are
/// read and where the mesh is not what was asked for.
fn note_inside(dir: &str, part: &Inside, made: &vortia_cases::Created) {
    let Ok(openings) = part.openings() else {
        return;
    };
    for o in &openings {
        out!(
            "    {}: {:.5} m wide, {:.4} m/s, Reynolds number {:.3e}",
            o.name,
            o.hydraulic_diameter,
            o.speed,
            o.reynolds
        );
    }
    let laminar = part.is_laminar().unwrap_or(false);
    let model = if laminar {
        "laminar"
    } else if part.model == vortia_cases::EddyModel::RealizableKEpsilon {
        "turbulent, realizable k-epsilon"
    } else {
        "turbulent, k-omega SST"
    };
    out!(
        "The flow is taken as {model}. Once solved, `vortia openings {dir}` gives the flow, the \
         pressure and the temperature at each opening"
    );
    if part.has_heat()
        && let Ok(Some(mixed)) = part.mixed_temperature()
    {
        out!("Once mixed, the streams are at {mixed:.3} K");
    }
    if made.bare_faces > 0 {
        fail!(
            "{} wall faces have no thin layers, because they do not fit there: the friction and the \
             heat on them are rough",
            made.bare_faces
        );
    }
    if !laminar && part.y_plus > 5.0 && part.y_plus < 30.0 {
        fail!(
            "between y-plus=5 and y-plus=30 neither the mesh nor the wall functions follow the layer \
             at the wall: the heat and the friction can read 20 % low; use y-plus=1, or 30 or more"
        );
    }
}

/// Says when a curve keeps its cells smaller than asked for: in a mesh study such meshes look
/// like a series and are not one.
fn note_finer_curve(geometry: &Geometry) {
    if let Some(chord) = geometry.finer_curve() {
        fail!(
            "a curve is cut into edges of {chord:.3} mm, shorter than the cells: \
             for a mesh study use cell sizes up to that, so that the curve is refined too"
        );
    }
}

/// `vortia new section DIR FILE.dxf [upstream=F] [downstream=F] [lateral=F] [scale=F] [NAME=VALUE...]`:
/// the 2D flow around the closed outlines of a DXF drawing (an airfoil section, a car's side
/// profile, a cylinder) in a wind tunnel drawn around them. The tunnel's sizes are multiples of
/// the bodies' largest size; the flow comes in from the left, the top and bottom are symmetry planes
/// and the bodies are the patch `body`.
fn from_section(dir: &str, file: &str, settings: &[&str]) -> ExitCode {
    let build = || -> Result<vortia_cases::Drawn, String> {
        let mut drawing = vortia_cad::dxf::read(Path::new(file)).map_err(|e| e.to_string())?;
        let mut tunnel = vortia_cad::dxf::Tunnel::default();
        let mut drawn = vortia_cases::Drawn::default();
        let mut sized = false;
        for setting in settings {
            if physics_setting(&mut drawn, setting)? {
                continue;
            }
            let (name, number) = number_setting(setting)?;
            match name {
                "upstream" => tunnel.upstream = number,
                "downstream" => tunnel.downstream = number,
                "lateral" => tunnel.lateral = number,
                "scale" => drawing.scale(number).map_err(|e| e.to_string())?,
                _ => {
                    sized |= name == "cell-size";
                    drawn.set(name, number).map_err(|e| e.to_string())?;
                }
            }
        }
        // The cells along the bodies are a fortieth of their size unless said, and grow out to
        // sixteen times that at the tunnel's walls.
        if let Some((lo, hi)) = drawing.bounds()
            && !sized
        {
            drawn.cell_size = ((hi.0 - lo.0).max(hi.1 - lo.1) / 40.0).max(1.0e-3);
        }
        if drawn.far_cell_size.is_none() {
            drawn.far_cell_size = Some(16.0 * drawn.cell_size);
        }
        drawn.sketch = drawing.around(tunnel).map_err(|e| e.to_string())?;
        for note in &drawing.notes {
            fail!("{note}");
        }
        Ok(drawn)
    };
    let drawn = match build() {
        Ok(d) => d,
        Err(message) => {
            fail!("{message}");
            return ExitCode::from(2);
        }
    };
    // A flow followed in time has its forces in a record, not in one last field.
    let forces = if drawn.unsteady.is_some() {
        format!("history {dir} {}", vortia_cases::FORCE_RECORD)
    } else {
        format!("forces {dir} {}", vortia_cad::dxf::BODY_PATCH)
    };
    let geometry = Geometry::Drawn(drawn);
    match vortia_cases::create(Path::new(dir), &geometry) {
        Ok(made) => {
            let _ = std::io::Write::write_fmt(
                &mut std::io::stdout(),
                format_args!(
                    "Wrote the flow around the section ({} cells, {} points) to {dir}; run it with `vortia solve {dir}` ({}), then `vortia {forces}`\n",
                    made.cells, made.points, made.application
                ),
            );
            note_finer_curve(&geometry);
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// `vortia new body DIR FILE.stl|.obj|.ply|.gltf|.glb|.step [scale=F] [NAME=VALUE...]`: the flow around a closed
/// surface in a wind tunnel, meshed by octree refinement. A STEP file carries its own unit; an
/// STL or OBJ is in metres unless `scale` says otherwise (0.001 for millimetres). `solid=MATERIAL`
/// (or `conductivity=W/mK`) makes the body a solid that conducts heat to the air, and `heat=W`
/// is the heat it generates; `vortia solid DIR` reads the result.
fn from_body(dir: &str, file: &str, settings: &[&str]) -> ExitCode {
    let build = || -> Result<vortia_cases::Body, String> {
        let mut surface = vortia_cad::load(Path::new(file)).map_err(|e| e.to_string())?;
        let mut rest = Vec::new();
        let mut material = None;
        let mut repair = false;
        for setting in settings {
            let (name, value) = setting
                .split_once('=')
                .ok_or_else(|| format!("'{setting}' is not NAME=VALUE"))?;
            // The material the body is made of is a word, not a number.
            if name == "solid" {
                material = Some(value);
                continue;
            }
            // `repair=1` welds, mends and winds the surface before the case is made.
            if name == "repair" {
                repair = value != "0";
                continue;
            }
            let number: f64 = value
                .parse()
                .map_err(|_| format!("'{value}' in '{setting}' is not a number"))?;
            // The unit of the file: 0.001 for millimetres.
            if name == "scale" {
                surface.scale(number).map_err(|e| e.to_string())?;
            } else {
                rest.push((name, number));
            }
        }
        if repair {
            let (mended, report) =
                vortia_mesh::repair::repair(&surface, vortia_mesh::repair::Options::default())
                    .map_err(|e| e.to_string())?;
            for line in report.describe() {
                out!("repair: {line}");
            }
            surface = mended;
        }
        let mut body = vortia_cases::Body::new(surface);
        if let Some(name) = material {
            body.set_material(name).map_err(|e| e.to_string())?;
        }
        for (name, number) in rest {
            body.set(name, number).map_err(|e| e.to_string())?;
        }
        Ok(body)
    };
    let body = match build() {
        Ok(b) => b,
        Err(message) => {
            fail!("{message}");
            return ExitCode::from(2);
        }
    };
    // The wall is one patch, or one for each named part of the surface.
    let walls = if body.by_part {
        vortia_mesh::bodymesh::part_patches(&body.surface, vortia_cases::BODY_PATCH)
    } else {
        None
    };
    match vortia_cases::create(Path::new(dir), &Geometry::Body(body)) {
        Ok(made) => {
            let forces = walls.map_or_else(
                || format!("`vortia forces {dir} {}`", vortia_cases::BODY_PATCH),
                |names| {
                    format!(
                        "`vortia forces {dir} PATCH` for each of {}",
                        names.join(", ")
                    )
                },
            );
            let solid = if made.solid_cells > 0 {
                format!(
                    " and the solid body ({} cells, in constant/solid); `vortia solid {dir}` reads its temperatures and the heat through its wall",
                    made.solid_cells
                )
            } else {
                String::new()
            };
            let _ = std::io::Write::write_fmt(
                &mut std::io::stdout(),
                format_args!(
                    "Wrote the flow around the body ({} cells, {} points){solid} to {dir}; run it with `vortia solve {dir}` ({}), then {forces}\n",
                    made.cells, made.points, made.application,
                ),
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// `vortia new fluent DIR CASE.cas.h5 [DATA.dat.h5] [wedge-angle=DEG] [iterations=N]
/// [turbulence=MODEL] [order=first|second] [wall-temperature=K|adiabatic]`: the Fluent case as a case of this engine, with the conditions its zones set; with its data file,
/// the saved solution is the start.
fn from_fluent(dir: &str, case: &str, rest: &[&str]) -> ExitCode {
    let mut options = vortia_cases::FluentOptions::default();
    let mut data = None;
    for arg in rest {
        if !arg.contains('=') && data.is_none() {
            data = Some(Path::new(arg));
            continue;
        }
        if let Some(word) = arg.strip_prefix("turbulence=") {
            let Some(model) = vortia_cases::FluentTurbulence::from_word(word) else {
                fail!(
                    "turbulence '{word}' is not one of fluent, kOmegaSST, kOmegaSST-SuzenHoffmann"
                );
                return ExitCode::from(2);
            };
            options.turbulence = model;
            continue;
        }
        if let Some(word) = arg.strip_prefix("order=") {
            let Some(order) = vortia_cases::SpaceOrder::from_word(word) else {
                fail!("order '{word}' is not first nor second");
                return ExitCode::from(2);
            };
            options.order = order;
            continue;
        }
        if let Some(word) = arg.strip_prefix("wall-temperature=") {
            let Some(heat) = vortia_cases::WallHeat::from_word(word) else {
                fail!(
                    "wall-temperature '{word}' is not a temperature in K between 0 and 10000, nor adiabatic"
                );
                return ExitCode::from(2);
            };
            options.wall_temperature = Some(heat);
            continue;
        }
        match number_setting(arg) {
            Ok(("wedge-angle", v)) => options.wedge_angle = v,
            Ok(("iterations", v)) if (1.0..=1.0e7).contains(&v) && v.fract() == 0.0 => {
                options.iterations = v as usize;
            }
            Ok(_) => {
                fail!(
                    "new fluent takes wedge-angle=DEG, iterations=N, turbulence=MODEL, order=first|second and wall-temperature=K, not '{arg}'"
                );
                return ExitCode::from(2);
            }
            Err(message) => {
                fail!("{message}");
                return ExitCode::from(2);
            }
        }
    }
    match vortia_cases::create_from_fluent(Path::new(dir), Path::new(case), data, &options) {
        Ok(made) => {
            let mut out = std::io::stdout();
            let model = match made.viscous {
                _ if options.turbulence != vortia_cases::FluentTurbulence::AsInFluent => {
                    "k-omega SST"
                }
                vortia_mesh::fluent_setup::Viscous::SpalartAllmaras => "Spalart-Allmaras",
                _ => "inviscid",
            };
            let start = if made.from_saved_solution {
                "starting from the saved solution"
            } else {
                "starting from the inlet's gas expanding into gas at rest"
            };
            let _ = writeln!(
                out,
                "Wrote the Fluent case ({} cells, {} points, {model}, gamma {:.4}) to {dir}, {start}",
                made.created.cells, made.created.points, made.gamma
            );
            for b in &made.boundaries {
                let _ = writeln!(out, "  {} ({}): {}", b.patch, b.kind, b.condition);
            }
            let _ = writeln!(
                out,
                "Run it with `vortia solve {dir}` ({})",
                made.created.application
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}
