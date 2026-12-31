// SPDX-License-Identifier: GPL-3.0-or-later
//! Flow cases as tools: made from a kind and its numbers, from an outline or from a geometry
//! file, read and changed file by file, and run.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};
use vortia_cases::{
    Airfoil, Body, Cavity, Channel, Drawn, Duct, DuctSection, Enclosure, EnclosureShape, Geometry,
    Impeller, Inside, Jet, Nozzle, NozzleKind, PIECE_EDGE, Physics, Plate, Profile, Revolved,
    StirredTank, TransonicAirfoil, TubeArrangement, TubeBank,
};
use vortia_mesh::elbow::MixingElbow;
use vortia_mesh::stl::Stl;
use vortia_sketch::Sketch;

use super::input::{add, entries, flag, head, maybe_number, maybe_text, sketch, text};
use super::{Done, Step, WholeFile};
use crate::app::{CaseView, FileEdit, Screen, VortiaApp};
use crate::summary::{self, Summary};

/// The largest file read or changed: a field with a value per cell is not for reading.
const MOST_BYTES: u64 = 400_000;
/// The most text of a file handed over at once.
const MOST_TEXT: usize = 40_000;

/// The most pieces or passages of a part that are listed.
const MOST_PIECES: usize = 60;

const BUSY: &str = "a run is going on: wait for it with case_results, or stop it with stop_case";

/// What a new case is made from, read on the UI thread and meshed on another.
pub(super) struct Plan {
    folder: PathBuf,
    kind: Source,
    drawing: Option<Sketch>,
    settings: Vec<(String, f64)>,
    /// What each piece of a part is: an inlet, an outlet…
    pieces: Vec<(String, String)>,
    physics: Option<Physics>,
    material: Option<String>,
    repair: bool,
    scale: Option<f64>,
}

enum Source {
    Plain(Box<Geometry>),
    Region,
    Around,
    Body(PathBuf),
    /// The space in a file, or the passage with this number of the solid in it.
    Inside(PathBuf, Option<usize>),
}

/// A folder name out of what the model called the case.
fn folder_name(name: &str) -> Result<String, String> {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let clean = head(clean.trim_matches('-'), 60);
    if clean.is_empty() {
        return Err("\"name\" needs a letter or a digit".to_owned());
    }
    Ok(clean.to_owned())
}

fn free(base: &Path, name: &str) -> Result<PathBuf, String> {
    std::iter::once(base.join(name))
        .chain((2..1000).map(|n| base.join(format!("{name}-{n}"))))
        .find(|path| !path.exists())
        .ok_or_else(|| format!("there are too many cases called \"{name}\""))
}

/// A geometry file of the person's: read whatever its folder, but only as a geometry.
fn geometry_file(path: &str, kinds: &[&str]) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    let known = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| kinds.iter().any(|k| e.eq_ignore_ascii_case(k)));
    if !known {
        return Err(format!("\"file\" must be one of: {}", kinds.join(", ")));
    }
    if !path.is_absolute() {
        return Err("\"file\" must be the whole path of the file".to_owned());
    }
    if !path.is_file() {
        return Err(format!("there is no file {}", path.display()));
    }
    Ok(path)
}

const SURFACES: [&str; 7] = ["step", "stp", "stl", "obj", "ply", "gltf", "glb"];

pub(super) fn plan(app: &VortiaApp, input: &Value) -> Result<Plan, String> {
    if matches!(&app.screen, Screen::Case(case) if case.running()) {
        return Err(BUSY.to_owned());
    }
    let folder = free(&app.assistant_rt.cases, &folder_name(text(input, "name")?)?)?;
    let drawing = || -> Result<Sketch, String> {
        if let Some(sketch) = sketch(input)? {
            return Ok(sketch);
        }
        let file = maybe_text(input, "file")?.ok_or("give an \"outline\", or a DXF as \"file\"")?;
        let path = geometry_file(file, &["dxf"])?;
        let mut drawing = vortia_cad::dxf::read(&path).map_err(|e| e.to_string())?;
        if let Some(scale) = maybe_number(input, "scale")? {
            drawing.scale(scale).map_err(|e| e.to_string())?;
        }
        drawing.sketch().map_err(|e| e.to_string())
    };
    let mut held = None;
    let plain = |g| Source::Plain(Box::new(g));
    let mut kind = match text(input, "kind")? {
        "channel" => plain(Geometry::Channel(Channel::default())),
        "heated-pipe" => plain(Geometry::Duct(Duct::new(DuctSection::Pipe))),
        "heated-channel" => plain(Geometry::Duct(Duct::new(DuctSection::Channel))),
        "tube-bank" => plain(Geometry::TubeBank(TubeBank::new(
            TubeArrangement::Staggered,
        ))),
        "tube-bank-inline" => plain(Geometry::TubeBank(TubeBank::new(TubeArrangement::InLine))),
        "stirred-tank" => plain(Geometry::StirredTank(StirredTank::default())),
        "impeller" => plain(Geometry::Impeller(Impeller::default())),
        "mixing-elbow" => plain(Geometry::Inside(
            Inside::elbow(&MixingElbow::default()).map_err(|e| e.to_string())?,
        )),
        "cavity" => plain(Geometry::Cavity(Cavity::default())),
        "enclosure" => plain(Geometry::Enclosure(Enclosure::default())),
        "plate" => plain(Geometry::Plate(Plate::default())),
        "plate-turbulent" => plain(Geometry::Plate(Plate::turbulent())),
        "airfoil" => plain(Geometry::Airfoil(Airfoil::default())),
        "airfoil-compressible" => plain(Geometry::TransonicAirfoil(TransonicAirfoil::default())),
        "nozzle" => plain(Geometry::Nozzle(Nozzle::new(NozzleKind::Planar))),
        "nozzle-axisymmetric" => plain(Geometry::Nozzle(Nozzle::new(NozzleKind::Axisymmetric))),
        "jet" => plain(Geometry::Jet(Jet::default())),
        "region" if maybe_text(input, "physics")? == Some("convection") => {
            plain(Geometry::Enclosure(Enclosure::drawn(drawing()?)))
        }
        "region" => {
            held = Some(drawing()?);
            Source::Region
        }
        "around" => {
            held = Some(drawing()?);
            Source::Around
        }
        "body" => Source::Body(geometry_file(text(input, "file")?, &SURFACES)?),
        "inside" => {
            let passage = maybe_number(input, "passage")?;
            if passage.is_some_and(|n| n < 1.0 || n.fract() != 0.0) {
                return Err("\"passage\" is a whole number, 1 for the most voluminous".to_owned());
            }
            Source::Inside(
                geometry_file(text(input, "file")?, &SURFACES)?,
                passage.map(|n| n as usize),
            )
        }
        other => {
            return Err(format!(
                "\"{other}\" is not a kind of case: channel, heated-pipe, heated-channel, tube-bank, \
                 tube-bank-inline, stirred-tank, impeller, mixing-elbow, cavity, enclosure, plate, plate-turbulent, airfoil, airfoil-compressible, nozzle, nozzle-axisymmetric, jet, region, around, body or inside"
            ));
        }
    };
    if let Some(name) = maybe_text(input, "profile")? {
        let foil = match &mut kind {
            Source::Plain(geometry) => match geometry.as_mut() {
                Geometry::Airfoil(a) => Some(a),
                Geometry::TransonicAirfoil(a) => Some(&mut a.foil),
                _ => None,
            },
            _ => None,
        }
        .ok_or("\"profile\" is for the kinds airfoil and airfoil-compressible")?;
        let profile = if name.eq_ignore_ascii_case("rae2822") {
            Profile::rae_2822()
        } else {
            Profile::read(&geometry_file(name, &["dat", "txt"])?)
        };
        foil.profile = Some(profile.map_err(|e| e.to_string())?);
    }
    let mut settings = Vec::new();
    for (name, value) in entries(input, "settings")? {
        let value = value
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("the setting \"{name}\" must be a number"))?;
        settings.push((name.clone(), value));
    }
    if text(input, "kind")? == "mixing-elbow" {
        // Its sizes make the surface, so they come before anything is said of its pieces.
        let mut sizes = MixingElbow::default();
        settings.retain(|(name, value)| !sizes.set(name, *value));
        kind = plain(Geometry::Inside(
            Inside::elbow(&sizes).map_err(|e| e.to_string())?,
        ));
    }
    let mut pieces = Vec::new();
    for (name, what) in entries(input, "pieces")? {
        let what = what.as_str().ok_or_else(|| {
            format!("the piece \"{name}\" is an inlet, an outlet, a symmetry or a wall")
        })?;
        pieces.push((name.clone(), what.to_owned()));
    }
    let physics = match maybe_text(input, "physics")? {
        None => None,
        Some("convection") if matches!(plain_kind(&kind), Some(Geometry::Enclosure(_))) => None,
        Some(word) => Some(Physics::from_word(word).ok_or_else(|| {
            "\"physics\" is laminar, potential or rans, or convection for a region".to_owned()
        })?),
    };
    let plan = Plan {
        folder,
        kind,
        drawing: held,
        settings,
        pieces,
        physics,
        material: maybe_text(input, "solid")?.map(str::to_owned),
        repair: flag(input, "repair", false)?,
        scale: maybe_number(input, "scale")?,
    };
    if plan.physics.is_some() && !matches!(plan.kind, Source::Region | Source::Around) {
        return Err("\"physics\" is for the kinds region and around".to_owned());
    }
    if plan.material.is_some() && !matches!(plan.kind, Source::Body(_)) {
        return Err("\"solid\" is for the kind body".to_owned());
    }
    if plan.repair && !matches!(plan.kind, Source::Body(_) | Source::Inside(..)) {
        return Err("\"repair\" is for the kinds body and inside".to_owned());
    }
    if !plan.pieces.is_empty()
        && !matches!(plan.kind, Source::Inside(..))
        && !matches!(plain_kind(&plan.kind), Some(Geometry::Inside(_)))
    {
        return Err("\"pieces\" is for the kinds inside and mixing-elbow".to_owned());
    }
    Ok(plan)
}

/// The geometry of a kind that needs nothing else read.
fn plain_kind(kind: &Source) -> Option<&Geometry> {
    match kind {
        Source::Plain(geometry) => Some(geometry),
        _ => None,
    }
}

fn set(geometry: &mut Geometry, name: &str, value: f64) -> Result<(), String> {
    match geometry {
        Geometry::Channel(c) => c.set(name, value),
        Geometry::Duct(d) => d.set(name, value),
        Geometry::TubeBank(b) => b.set(name, value),
        Geometry::StirredTank(t) => t.set(name, value),
        Geometry::Impeller(w) => w.set(name, value),
        Geometry::Cavity(c) => c.set(name, value),
        Geometry::Enclosure(e) => e.set(name, value),
        Geometry::Plate(p) => p.set(name, value),
        Geometry::Nozzle(n) => n.set(name, value),
        Geometry::Jet(j) => j.set(name, value),
        Geometry::Drawn(d) => d.set(name, value),
        Geometry::Airfoil(a) => a.set(name, value),
        Geometry::TransonicAirfoil(a) => a.set(name, value),
        Geometry::Body(b) => b.set(name, value),
        Geometry::Revolved(r) => r.set(name, value),
        Geometry::Inside(i) => i.set(name, value),
    }
    .map_err(|e| e.to_string())
}

/// The space inside a solid part, with a note of the passages it has.
fn space_in(solid: &Stl, taken: usize, notes: &mut Vec<String>) -> Result<Inside, String> {
    let (part, passages) = Inside::of_solid(solid, taken, PIECE_EDGE).map_err(|e| e.to_string())?;
    let each: Vec<String> = passages
        .found
        .iter()
        .take(MOST_PIECES)
        .enumerate()
        .map(|(n, (volume, openings))| {
            format!(
                "passage {} of {volume:.3e} m3 with {openings} openings",
                n + 1
            )
        })
        .collect();
    notes.push(format!(
        "the solid has {} passages, and number {taken} was taken: {}",
        passages.found.len(),
        each.join("; ")
    ));
    if passages.not_flat > 0 {
        notes.push(format!(
            "{} holes come out through a face that is not flat, and their passages are left out",
            passages.not_flat
        ));
    }
    Ok(part)
}

/// Makes the geometry, meshes it and writes the case. Slow: called off the UI thread.
pub(super) fn make(mut plan: Plan) -> Result<Done, String> {
    let mut notes = Vec::new();
    let settings = std::mem::take(&mut plan.settings);
    let mut geometry = match plan.kind {
        Source::Plain(geometry) => *geometry,
        Source::Region => region(plan.drawing.clone(), plan.physics)?,
        Source::Around => around(plan.drawing.clone(), plan.physics, &settings, &mut notes)?,
        Source::Body(file) => {
            let surface = surface(&file, plan.scale, plan.repair, &mut notes)?;
            let mut body = Body::new(surface);
            if let Some(name) = &plan.material {
                body.set_material(name).map_err(|e| e.to_string())?;
            }
            Geometry::Body(body)
        }
        Source::Inside(file, passage) => {
            let surface = surface(&file, plan.scale, plan.repair, &mut notes)?;
            Geometry::Inside(match passage {
                Some(taken) => space_in(&surface, taken, &mut notes)?,
                None => Inside::new(surface),
            })
        }
    };
    if let Geometry::Inside(part) = &mut geometry {
        for (name, what) in &plan.pieces {
            part.set_piece(name, what).map_err(|e| e.to_string())?;
        }
    }
    for (name, value) in &settings {
        if !(plan_tunnel(name) && matches!(geometry, Geometry::Drawn(_))) {
            set(&mut geometry, name, *value)?;
        }
    }
    if let Geometry::Inside(part) = &geometry {
        part.openings()
            .map_err(|e| format!("{e}. {}", pieces_of(part)))?;
    }
    if let Geometry::Revolved(r) = &geometry
        && r.quasi_one_d().is_ok_and(|theory| !theory.choked)
    {
        notes.push(
            "this nozzle does not choke: the engine loses too much pressure in so slow a flow, \
             so do not rely on its mass flow"
                .to_owned(),
        );
    }
    let made = match vortia_cases::create(&plan.folder, &geometry) {
        Ok(made) => made,
        Err(e) => {
            // The folder was not there before: what a failed mesh left in it is ours.
            let _ = std::fs::remove_dir_all(&plan.folder);
            return Err(e.to_string());
        }
    };
    if let Geometry::Drawn(Drawn { sketch, .. })
    | Geometry::Revolved(Revolved { sketch, .. })
    | Geometry::Enclosure(Enclosure {
        shape: EnclosureShape::Drawn(Drawn { sketch, .. }),
        ..
    }) = &geometry
    {
        sketch
            .save(&plan.folder.join("sketch.vortia-sketch"))
            .map_err(|e| e.to_string())?;
    }
    let mut out = about(&plan.folder, &summary::read(&plan.folder));
    add(&mut out, "cells", json!(made.cells));
    if made.solid_cells > 0 {
        add(&mut out, "solid_cells", json!(made.solid_cells));
    }
    if !notes.is_empty() {
        add(&mut out, "notes", json!(notes));
    }
    add(
        &mut out,
        "next",
        json!("read_case shows its files, run_case solves it, case_results reads it"),
    );
    Ok(Done {
        folder: Some(plan.folder),
        value: out,
    })
}

/// The surface of a file, at its scale and mended if asked.
fn surface(
    file: &Path,
    scale: Option<f64>,
    repair: bool,
    notes: &mut Vec<String>,
) -> Result<Stl, String> {
    let mut surface = vortia_cad::load(file).map_err(|e| e.to_string())?;
    if let Some(scale) = scale {
        surface.scale(scale).map_err(|e| e.to_string())?;
    }
    if repair {
        let (mended, report) =
            vortia_mesh::repair::repair(&surface, vortia_mesh::repair::Options::default())
                .map_err(|e| e.to_string())?;
        notes.extend(report.describe());
        surface = mended;
    }
    Ok(surface)
}

/// The pieces of a part with where they are, to tell which are its inlets and outlets.
fn pieces_of(part: &Inside) -> String {
    let mut pieces: Vec<_> = part
        .surface
        .parts
        .iter()
        .zip(part.surface.part_places())
        .collect();
    pieces.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    let each: Vec<String> = pieces
        .iter()
        .take(MOST_PIECES)
        .map(|(piece, (area, [x, y, z]))| {
            format!(
                "{} ({area:.3e} m², at {x:.4}, {y:.4}, {z:.4} m)",
                piece.name
            )
        })
        .collect();
    format!(
        "Its {} pieces, the widest first: {}",
        pieces.len(),
        each.join("; ")
    )
}

/// The settings of [`Source::Around`] that size its tunnel and not the case.
fn plan_tunnel(name: &str) -> bool {
    matches!(name, "upstream" | "downstream" | "lateral")
}

fn region(sketch: Option<Sketch>, physics: Option<Physics>) -> Result<Geometry, String> {
    let sketch = sketch.ok_or("the region has no outline")?;
    // An edge named `axis` makes the drawing the half section of a body of revolution.
    if Revolved::is_axisymmetric(&sketch) {
        if physics.is_some() {
            return Err(
                "a region with an edge named axis is solved as a compressible flow: leave \
                 \"physics\" out"
                    .to_owned(),
            );
        }
        return Ok(Geometry::Revolved(Revolved {
            sketch,
            ..Default::default()
        }));
    }
    Ok(Geometry::Drawn(Drawn {
        sketch,
        physics: physics.unwrap_or_default(),
        ..Default::default()
    }))
}

fn around(
    sketch: Option<Sketch>,
    physics: Option<Physics>,
    settings: &[(String, f64)],
    notes: &mut Vec<String>,
) -> Result<Geometry, String> {
    let sketch = sketch.ok_or("there is no outline to put the flow around")?;
    let mut drawing =
        vortia_cad::dxf::parse(sketch.to_dxf().as_bytes()).map_err(|e| e.to_string())?;
    let mut tunnel = vortia_cad::dxf::Tunnel::default();
    let mut drawn = Drawn {
        physics: physics.unwrap_or_default(),
        ..Default::default()
    };
    for (name, value) in settings {
        match name.as_str() {
            "upstream" => tunnel.upstream = *value,
            "downstream" => tunnel.downstream = *value,
            "lateral" => tunnel.lateral = *value,
            _ => {}
        }
    }
    // The cells along the body are a fortieth of its size unless said, and grow out to sixteen
    // times that at the walls of the tunnel.
    if let Some((lo, hi)) = drawing.bounds() {
        drawn.cell_size = ((hi.0 - lo.0).max(hi.1 - lo.1) / 40.0).max(1.0e-3);
    }
    let along = settings.iter().find(|(n, _)| n == "cell-size");
    drawn.far_cell_size = Some(16.0 * along.map_or(drawn.cell_size, |(_, v)| *v));
    drawn.sketch = drawing.around(tunnel).map_err(|e| e.to_string())?;
    notes.extend(drawing.notes.iter().cloned());
    Ok(Geometry::Drawn(drawn))
}

/// What a case is, from the summary of its folder.
pub(super) fn about(dir: &Path, summary: &Summary) -> Value {
    let mesh = match &summary.mesh {
        None => Value::Null,
        Some(Err(why)) => json!({"error": why}),
        Some(Ok(mesh)) => json!({
            "cells": mesh.cells,
            "patches": mesh.patches.iter()
                .map(|p| json!({"name": p.name, "kind": p.kind, "faces": p.faces}))
                .collect::<Vec<_>>(),
        }),
    };
    let times = &summary.times;
    json!({
        "case": dir.display().to_string(),
        "solver": summary.application,
        "start": summary.start_time, "end": summary.end_time, "step": summary.delta_t,
        "mesh": mesh,
        "times_written": times.len(), "latest": times.last(),
        "fields": summary.fields,
    })
}

/// The case folders the assistant may open: the person's recent ones and the ones in its own
/// folder.
fn known(app: &VortiaApp) -> Vec<PathBuf> {
    let is_case = |p: &PathBuf| p.join("system").join("controlDict").is_file();
    let mut out: Vec<PathBuf> = app
        .prefs
        .recent
        .iter()
        .filter(|p| is_case(p))
        .cloned()
        .collect();
    if let Ok(dir) = std::fs::read_dir(&app.assistant_rt.cases) {
        let mut own: Vec<PathBuf> = dir.flatten().map(|e| e.path()).filter(is_case).collect();
        own.sort();
        out.extend(
            own.into_iter()
                .take(200)
                .filter(|p| !app.prefs.recent.contains(p)),
        );
    }
    out
}

pub(super) fn list(app: &VortiaApp) -> Value {
    let open = match &app.screen {
        Screen::Case(case) => Some(case.dir.display().to_string()),
        Screen::Welcome => None,
    };
    let cases: Vec<String> = known(app).iter().map(|p| p.display().to_string()).collect();
    json!({"open": open, "cases": cases})
}

pub(super) fn open(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let asked = PathBuf::from(text(input, "case")?);
    let known = known(app);
    let dir = known
        .iter()
        .find(|p| **p == asked)
        .or_else(|| {
            known
                .iter()
                .find(|p| p.file_name() == Some(asked.as_os_str()))
        })
        .cloned()
        .ok_or("that is not one of the cases of list_cases; the person can open any other")?;
    open_folder(app, &dir)?;
    Ok(about(&dir, &summary::read(&dir)))
}

/// Opens a case, but never over edits the person has not saved.
pub(super) fn open_folder(app: &mut VortiaApp, dir: &Path) -> Result<(), String> {
    if let Screen::Case(case) = &app.screen {
        if case.running() {
            return Err(BUSY.to_owned());
        }
        if case.dir != dir && case.pending_edits() {
            return Err(UNSAVED.to_owned());
        }
    }
    if matches!(&app.screen, Screen::Case(case) if case.dir == dir) {
        app.home = false;
        return Ok(());
    }
    app.open_case(dir)
}

const UNSAVED: &str =
    "the case has edits the person has not saved: ask them to save or revert them first";

pub(super) fn case(app: &mut VortiaApp) -> Result<&mut CaseView, String> {
    match &mut app.screen {
        Screen::Case(case) => Ok(case),
        Screen::Welcome => {
            Err("no case is open: create_flow_case makes one and open_case opens one".to_owned())
        }
    }
}

/// A file of the case that can be read or changed: the ones of `system` and `constant` and the
/// starting fields, never the mesh and never anything outside the folder.
fn inside(case: &CaseView, name: &str) -> Result<PathBuf, String> {
    let relative = Path::new(name);
    let start = case.start_time();
    let parts: Vec<&str> = relative
        .components()
        .map(|c| match c {
            Component::Normal(p) => p.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or("the file is named from the case's folder, such as system/fvSolution")?;
    let allowed = match parts.as_slice() {
        ["constant", rest @ ..] => !rest.is_empty() && !rest.contains(&"polyMesh"),
        ["system", _, ..] => true,
        [first, _, ..] => *first == start || *first == "0",
        _ => false,
    };
    if !allowed {
        return Err("only the files of system, constant (not the mesh) and 0".to_owned());
    }
    let root = case.dir.canonicalize().map_err(|e| e.to_string())?;
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|e| format!("{name}: {e}"))?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err(format!("{name} is not a file of the case"));
    }
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > MOST_BYTES {
        return Err(format!(
            "{name} has {size} bytes: it is data and not settings"
        ));
    }
    Ok(path)
}

fn files(dir: &Path, name: &str, out: &mut Vec<String>, depth: usize) {
    let Ok(read) = std::fs::read_dir(dir.join(name)) else {
        return;
    };
    let mut found: Vec<_> = read.flatten().collect();
    found.sort_by_key(std::fs::DirEntry::file_name);
    for entry in found {
        let file = entry.file_name().to_string_lossy().into_owned();
        let below = format!("{name}/{file}");
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && file != "polyMesh" && depth > 0 {
            files(dir, &below, out, depth - 1);
        } else if kind.is_file() && out.len() < 200 {
            out.push(below);
        }
    }
}

pub(super) fn read(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let case = case(app)?;
    let Some(name) = maybe_text(input, "file")? else {
        let mut out = about(&case.dir, &summary::read(&case.dir));
        let mut names = Vec::new();
        for folder in ["system", "constant", case.start_time().as_str()] {
            files(&case.dir, folder, &mut names, 2);
        }
        add(&mut out, "files", json!(names));
        add(&mut out, "running", json!(case.running()));
        return Ok(out);
    };
    let path = inside(case, name)?;
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let cut = head(&text, MOST_TEXT);
    Ok(json!({"file": name, "text": cut, "whole": cut.len() == text.len()}))
}

/// Puts text in the place of text in a file of the case, once, and only if it still reads.
pub(super) fn edit(app: &mut VortiaApp, input: &Value) -> Result<(Value, WholeFile), String> {
    let case = case(app)?;
    if case.running() {
        return Err(BUSY.to_owned());
    }
    if case.pending_edits() {
        return Err(UNSAVED.to_owned());
    }
    let name = text(input, "file")?;
    let (find, replace) = (text(input, "find")?, text(input, "replace")?);
    let path = inside(case, name)?;
    let before = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let after = match before.matches(find).count() {
        _ if find.is_empty() => return Err("\"find\" is empty".to_owned()),
        0 => {
            return Err(format!(
                "{name} does not have that text: read it with read_case"
            ));
        }
        1 => before.replacen(find, replace, 1),
        n => {
            return Err(format!(
                "{name} has that text {n} times: give more of the lines around the one to change"
            ));
        }
    };
    // A file the engine could read has to stay one it can read.
    let read = vortia_solvers::case::read_dict(&path).is_ok();
    vortia_foamfile::write::atomic(&path, after.as_bytes()).map_err(|e| e.to_string())?;
    if read && let Err(why) = vortia_solvers::case::read_dict(&path) {
        vortia_foamfile::write::atomic(&path, before.as_bytes()).map_err(|e| e.to_string())?;
        return Err(format!(
            "{name} would not read with that change, so it is as it was: {why}"
        ));
    }
    refresh(case);
    app.home = false;
    let file = WholeFile {
        path,
        before,
        after,
    };
    Ok((json!({"file": name, "changed": true}), file))
}

/// Forgets what the case's tabs have read of files that have changed under them.
pub(super) fn refresh(case: &mut CaseView) {
    case.form = None;
    case.form_message = None;
    case.conditions = None;
    case.conditions_rx = None;
    case.conditions_message = None;
    for edit in [
        &mut case.numerics,
        &mut case.schemes,
        &mut case.fluid,
        &mut case.turbulence,
        &mut case.transport,
    ] {
        *edit = FileEdit::default();
    }
    case.summary_stale = true;
}

pub(super) fn run(app: &mut VortiaApp, ctx: &eframe::egui::Context) -> Result<Value, String> {
    let case = case(app)?;
    if case.running() {
        return Err(BUSY.to_owned());
    }
    if case.pending_edits() {
        return Err(UNSAVED.to_owned());
    }
    app.home = false;
    app.start_run(ctx);
    let case = self::case(app)?;
    if !case.running() {
        return Err(match &case.outcome {
            Some(crate::session::Outcome::Failed(why)) => why.clone(),
            _ => "the engine did not start".to_owned(),
        });
    }
    Ok(json!({"running": true, "next": "case_results waits for the end and reads what it wrote"}))
}

pub(super) fn stop(app: &mut VortiaApp) -> Result<Value, String> {
    if !case(app)?.running() {
        return Err("nothing is running".to_owned());
    }
    app.stop_run();
    Ok(json!({"stopping": true, "next": "what it wrote so far stays; case_results reads it"}))
}

/// Puts back the text a step found in a file, if nothing has changed it since.
pub(super) fn put_back(app: &mut VortiaApp, step: &Step) -> bool {
    let Some(file) = &step.file else {
        return true;
    };
    if matches!(&app.screen, Screen::Case(case) if case.running() || case.pending_edits()) {
        return false;
    }
    let same = std::fs::read_to_string(&file.path).is_ok_and(|now| now == file.after);
    if !same || vortia_foamfile::write::atomic(&file.path, file.before.as_bytes()).is_err() {
        return false;
    }
    if let Screen::Case(case) = &mut app.screen {
        refresh(case);
    }
    true
}
