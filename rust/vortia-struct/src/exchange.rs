// SPDX-License-Identifier: GPL-3.0-or-later
//! Nastran `.bdf` and Abaqus `.inp` files for plane frames and trusses.
//!
//! These are the two decks most structural analysts already have, so a model can arrive from one
//! and leave for the other. Only what a plane frame is made of is understood; anything that would
//! change the answer (a shell, a spring element, a pressure load, a coordinate system) is refused
//! with a message that names it, and what cannot change it (a `PARAM`, an output request) is
//! listed in [`Imported::notes`] and ignored. A model is never imported with a load silently
//! dropped.
//!
//! **Nastran** (free format with commas or fixed 8-column fields on reading, free format on
//! writing): `GRID`, `MAT1`, `PBAR`, `PROD`, `CBAR`, `CROD`, `CONROD`, `CONM2`, `SPC`, `SPC1`,
//! `FORCE`, `MOMENT` and `PLOAD1` (types `FXE` and `FYE`/`FZE`, scales `LE` and `FR`). The plane is
//! x-y. A bar's orientation vector either lies in that plane (then `I1` is the in-plane second
//! moment and pin flag 6 releases the in-plane moment) or points along z (then `I2` and flag 5).
//! Written bars take a vector in the plane, so `I1` is the in-plane moment and `FYE` the transverse
//! load.
//!
//! **Abaqus**: `*NODE`, `*ELEMENT` of type `B21`, `T2D2` and `MASS`, `*NSET`, `*ELSET`,
//! `*MATERIAL` with `*ELASTIC` and `*DENSITY`, `*BEAM GENERAL SECTION` (the planar form: first
//! section axis `(0, 0, -1)`, `I11` the in-plane second moment), `*SOLID SECTION`, `*MASS`,
//! `*BOUNDARY` and `*CLOAD`. Loads on members are not exchanged with Abaqus.
//!
//! The depth and shear area of a section are not in either format: they are estimated from the
//! area and the second moment as an equivalent rectangle, and the notes say so.

use crate::model::{
    Kind, LoadKind, Material, Member, MemberLoad, Model, Node, NodeLoad, NodeMass, Section, Support,
};
use crate::{Error, Result};
use std::collections::HashMap;
use std::fmt::Write;

mod frames3d;
pub use frames3d::{ImportedSpace, read_nastran_space, write_nastran_space};

/// A model read from a deck, and what was left out of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub model: Model,
    /// Cards or keywords that were ignored because they cannot change the answer, and estimates
    /// made along the way.
    pub notes: Vec<String>,
}

fn fail<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(what.into()))
}

fn fail_at<T>(line: usize, what: impl Into<String>) -> Result<T> {
    Err(Error::Parse {
        line,
        what: what.into(),
    })
}

/// A section from the area and the in-plane second moment alone.
fn estimated_section(name: String, a: f64, i: f64, iy: f64, j: f64) -> Section {
    Section {
        name,
        a,
        i,
        depth: (12.0 * i / a).sqrt(),
        shear_area: 5.0 * a / 6.0,
        iy,
        j,
        width: 0.0,
    }
}

/// A truss bar's section: the circle of that area.
fn bar_section(name: String, a: f64) -> Section {
    Section {
        name,
        a,
        i: a * a / (4.0 * std::f64::consts::PI),
        depth: (4.0 * a / std::f64::consts::PI).sqrt(),
        shear_area: 0.9 * a,
        iy: 0.0,
        j: 0.0,
        width: 0.0,
    }
}

/// Nastran decks carry no units: they are read as the consistent set the solver works in.
const UNITS_NOTE: &str =
    "Nastran decks have no units: the numbers are read as metres, newtons and pascals";

const ESTIMATE_NOTE: &str = "The depth and shear area of the sections are estimated from their \
                             area and second moment as an equivalent rectangle";

// ---------------------------------------------------------------- Nastran ----

/// A real number as Nastran writes it: `2.1E11`, always with a point.
fn real(v: f64) -> String {
    let s = format!("{v:E}");
    match s.split_once('E') {
        Some((m, e)) if !m.contains('.') => format!("{m}.0E{e}"),
        _ => s,
    }
}

fn is_positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// A Nastran number, including the short exponent form `1.0-3` for `1.0E-3`.
fn nastran_number(text: &str) -> Option<f64> {
    let t = text.trim().replace(['D', 'd'], "E");
    if t.is_empty() {
        return None;
    }
    if let Ok(v) = t.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    let split = t
        .char_indices()
        .skip(1)
        .filter(|(i, c)| {
            (*c == '+' || *c == '-') && !matches!(t.as_bytes().get(i - 1), Some(b'E' | b'e'))
        })
        .map(|(i, _)| i)
        .last()?;
    let v: f64 = format!("{}E{}", &t[..split], &t[split..]).parse().ok()?;
    v.is_finite().then_some(v)
}

/// One logical card: its name and its fields, 1-based like the Quick Reference Guide.
struct Card {
    name: String,
    fields: Vec<String>,
    line: usize,
    /// A large-field card: its lines carry four fields instead of eight.
    large: bool,
}

impl Card {
    fn text(&self, n: usize) -> &str {
        self.fields.get(n - 1).map_or("", |s| s.trim())
    }

    fn blank(&self, n: usize) -> bool {
        self.text(n).is_empty()
    }

    fn real(&self, n: usize, what: &str) -> Result<Option<f64>> {
        let t = self.text(n);
        if t.is_empty() {
            return Ok(None);
        }
        match nastran_number(t) {
            Some(v) => Ok(Some(v)),
            None => fail_at(
                self.line,
                format!(
                    "{} field {n} ({what}) must be a number, got \"{t}\"",
                    self.name
                ),
            ),
        }
    }

    fn need(&self, n: usize, what: &str) -> Result<f64> {
        match self.real(n, what)? {
            Some(v) => Ok(v),
            None => fail_at(self.line, format!("{} needs field {n} ({what})", self.name)),
        }
    }

    fn id(&self, n: usize, what: &str) -> Result<Option<i64>> {
        let t = self.text(n);
        if t.is_empty() {
            return Ok(None);
        }
        match t.parse::<i64>() {
            Ok(v) => Ok(Some(v)),
            Err(_) => fail_at(
                self.line,
                format!(
                    "{} field {n} ({what}) must be an integer, got \"{t}\"",
                    self.name
                ),
            ),
        }
    }

    fn need_id(&self, n: usize, what: &str) -> Result<i64> {
        match self.id(n, what)? {
            Some(v) => Ok(v),
            None => fail_at(self.line, format!("{} needs field {n} ({what})", self.name)),
        }
    }
}

/// What the case control section of a deck selects.
#[derive(Default)]
struct CaseControl {
    /// The single-point constraint set (`SPC = n`).
    spc: Option<i64>,
    /// The load set (`LOAD = n`).
    load: Option<i64>,
    /// How many subcases there are; only the first is read.
    subcases: usize,
    /// The solution sequence of the executive control (`SOL 101`).
    sol: Option<String>,
    /// Requests that were left out.
    notes: Vec<String>,
}

/// Reads `SPC` and `LOAD` of the global case and of the first subcase, and refuses the requests
/// that would change the answer (a thermal load, a dynamic load) when they are selected.
fn case_control(text: &str) -> Result<CaseControl> {
    let mut cc = CaseControl::default();
    for (k, raw) in text.lines().enumerate() {
        let body = raw.split('$').next().unwrap_or("").trim();
        let upper = body.to_ascii_uppercase();
        if upper.starts_with("BEGIN BULK") {
            break;
        }
        if upper.starts_with("SUBCASE") {
            cc.subcases += 1;
            continue;
        }
        if let Some(rest) = upper
            .strip_prefix("SOL ")
            .or_else(|| upper.strip_prefix("SOL\t"))
        {
            cc.sol = Some(rest.trim().to_owned());
            continue;
        }
        if cc.subcases > 1 {
            continue;
        }
        let Some((key, value)) = upper.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        let id = value.parse::<i64>().ok();
        match key {
            "SPC" => cc.spc = id,
            "LOAD" => cc.load = id,
            _ if key.starts_with("TEMP") && (key.contains("LOAD") || key.contains("MATE")) => {
                return fail_at(
                    k + 1,
                    format!("{key} = {value}: thermal loads are not supported"),
                );
            }
            "THERMAL" | "FLUX" | "HDOT" => {
                return fail_at(
                    k + 1,
                    format!("{key}: heat transfer analyses are not supported"),
                );
            }
            "DLOAD" | "TSTEP" | "TSTEPNL" | "NLPARM" | "FREQUENCY" | "RANDOM" => {
                // The model is still the model: say what was not read.
                let note =
                    format!("{key} = {value}: dynamic loads and analysis requests are not read");
                if !cc.notes.contains(&note) {
                    cc.notes.push(note);
                }
            }
            _ => {}
        }
    }
    Ok(cc)
}

/// What the executive and case control ask for that is not read, as notes.
fn control_notes(control: &CaseControl, notes: &mut Vec<String>) {
    if let Some(sol) = control
        .sol
        .as_deref()
        .filter(|s| !matches!(*s, "101" | "1" | "SESTATIC"))
    {
        notes.push(format!(
            "The deck asks for solution sequence {sol}: only the model, its supports and its loads are read"
        ));
    }
    notes.extend(control.notes.iter().cloned());
    if control.subcases > 1 {
        notes.push(format!(
            "The deck has {} subcases: only the first one is read",
            control.subcases
        ));
    }
}

/// Splits a Nastran deck into logical cards, joining continuation lines. Fixed 8-column,
/// free (comma) and large-field (16-column, `GRID*`) cards are understood.
fn cards(text: &str) -> Result<(Vec<Card>, Vec<String>)> {
    let mut notes = Vec::new();
    let mut out: Vec<Card> = Vec::new();
    let mut in_bulk = !text
        .lines()
        .any(|l| l.trim().to_ascii_uppercase().starts_with("BEGIN BULK"));
    for (k, raw) in text.lines().enumerate() {
        let line = k + 1;
        let body = raw.split('$').next().unwrap_or("").trim_end();
        if body.trim().is_empty() {
            continue;
        }
        let upper = body.trim().to_ascii_uppercase();
        if !in_bulk {
            if upper.starts_with("BEGIN BULK") {
                in_bulk = true;
            }
            continue;
        }
        if upper.starts_with("ENDDATA") {
            break;
        }
        if upper.starts_with("INCLUDE") {
            return fail_at(
                line,
                format!(
                    "{}: the deck refers to another file; open the deck as a file so that it can be found",
                    body.trim()
                ),
            );
        }
        let free = body.contains(',');
        let body = if free {
            body.to_owned()
        } else {
            expand_tabs(body)
        };
        let first = body.chars().next().unwrap_or(' ');
        let continuation = matches!(first, ' ' | '\t' | '+' | ',' | '*');
        let head: String = body.chars().take(8).collect();
        let large = first == '*' || head.trim_end().ends_with('*');
        let fields: Vec<String> = if free {
            body.split(',').map(|s| s.trim().to_owned()).collect()
        } else {
            let chars: Vec<char> = body.chars().collect();
            let (lead, rest) = chars.split_at(chars.len().min(8));
            let width = if large { 16 } else { 8 };
            std::iter::once(lead.iter().collect::<String>().trim().to_owned())
                .chain(
                    rest.chunks(width)
                        .take(if large { 4 } else { 8 })
                        .map(|c| c.iter().collect::<String>().trim().to_owned()),
                )
                .collect()
        };
        if continuation {
            let Some(card) = out.last_mut() else {
                return fail_at(line, "A continuation line comes before any card");
            };
            let width = if card.large || large { 4 } else { 8 };
            let mut more: Vec<String> = fields.into_iter().skip(1).collect();
            more.truncate(width);
            more.resize(width, String::new());
            card.fields
                .resize(card.fields.len().div_ceil(width) * width, String::new());
            card.fields.extend(more);
            card.large |= large;
            continue;
        }
        let mut name = fields
            .first()
            .cloned()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if let Some(stripped) = name.strip_suffix('*') {
            name = stripped.trim_end().to_owned();
        }
        let width = if large { 4 } else { 8 };
        let mut rest: Vec<String> = fields.into_iter().skip(1).collect();
        rest.truncate(width);
        rest.resize(width, String::new());
        out.push(Card {
            name,
            fields: rest,
            line,
            large,
        });
    }
    if out.is_empty() {
        notes.push("The deck has no bulk data".to_owned());
    }
    Ok((out, notes))
}

/// Tabs advance to the next multiple of eight columns.
fn expand_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            let pad = 8 - out.chars().count() % 8;
            out.extend(std::iter::repeat_n(' ', pad));
        } else {
            out.push(c);
        }
    }
    out
}

/// The degrees of freedom of a Nastran component string that a plane frame has: 1, 2 and 6.
fn components(card: &Card, text: &str, notes: &mut Vec<String>) -> Result<[bool; 3]> {
    let mut held = [false; 3];
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        match c {
            '1' => held[0] = true,
            '2' => held[1] = true,
            '6' => held[2] = true,
            '0' => {}
            '3'..='5' => {
                let note =
                    "Out-of-plane degrees of freedom (3, 4 and 5) of the supports are ignored: \
                            the model is a plane frame"
                        .to_owned();
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            _ => {
                return fail_at(
                    card.line,
                    format!("{}: \"{text}\" is not a list of components", card.name),
                );
            }
        }
    }
    Ok(held)
}

struct Orientation {
    /// Whether the orientation vector lies in the x-y plane (so `I1` bends in the plane).
    in_plane: bool,
    /// The element y axis (plane 1) or z axis (v along z), unit, in the x-y plane: the direction of
    /// transverse loads and its sign against the member's left.
    transverse: [f64; 2],
}

fn orientation(
    card: &Card,
    a: [f64; 3],
    b: [f64; 3],
    grid: &HashMap<i64, [f64; 3]>,
) -> Result<Orientation> {
    if !card.text(8).is_empty()
        && !card.text(8).eq_ignore_ascii_case("GGG")
        && nastran_number(card.text(8)).is_none()
    {
        return fail_at(
            card.line,
            format!(
                "CBAR {}: only the basic system (offt GGG) is supported",
                card.text(1)
            ),
        );
    }
    let v = if card.blank(6) && card.blank(7) {
        let g0 = card.need_id(5, "G0")?;
        let Some(p) = grid.get(&g0) else {
            return fail_at(
                card.line,
                format!("CBAR refers to the grid {g0}, which does not exist"),
            );
        };
        [p[0] - a[0], p[1] - a[1], p[2] - a[2]]
    } else {
        [
            card.need(5, "X1")?,
            card.need(6, "X2")?,
            card.need(7, "X3")?,
        ]
    };
    let x = [b[0] - a[0], b[1] - a[1]];
    let len = x[0].hypot(x[1]);
    if len <= 0.0 {
        return fail_at(card.line, "A CBAR starts and ends at the same point");
    }
    let x = [x[0] / len, x[1] / len];
    let vlen = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !is_positive(vlen) {
        return fail_at(card.line, "The orientation vector of a CBAR is zero");
    }
    let v = [v[0] / vlen, v[1] / vlen, v[2] / vlen];
    if v[2].abs() > 1.0 - 1e-9 {
        // z_e = x_e × v, the in-plane transverse axis of plane 2.
        let z = [x[1] * v[2], -x[0] * v[2]];
        return Ok(Orientation {
            in_plane: false,
            transverse: z,
        });
    }
    if v[2].abs() < 1e-9 {
        let along = v[0] * x[0] + v[1] * x[1];
        let perp = [v[0] - along * x[0], v[1] - along * x[1]];
        let n = perp[0].hypot(perp[1]);
        if n < 1e-9 {
            return fail_at(
                card.line,
                "The orientation vector of a CBAR is along the bar",
            );
        }
        return Ok(Orientation {
            in_plane: true,
            transverse: [perp[0] / n, perp[1] / n],
        });
    }
    fail_at(
        card.line,
        "The orientation vector of a CBAR must lie in the x-y plane or point along z",
    )
}

/// The single-point constraint sets the case selects (`SPCADD` expanded).
fn choose_spc(cards: &[Card], cc: &CaseControl) -> Result<Vec<i64>> {
    let wanted = match cc.spc {
        Some(id) => id,
        None => {
            let mut all: Vec<i64> = cards
                .iter()
                .filter(|c| matches!(c.name.as_str(), "SPC" | "SPC1"))
                .filter_map(|c| c.id(1, "SID").ok().flatten())
                .collect();
            all.sort_unstable();
            all.dedup();
            match all.len() {
                0 | 1 => return Ok(all),
                _ => {
                    return fail(format!(
                        "The deck has several constraint sets ({}) and its case control does not choose one with SPC = n",
                        all.iter()
                            .map(i64::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        }
    };
    let add = cards
        .iter()
        .find(|c| c.name == "SPCADD" && c.id(1, "SID").ok().flatten() == Some(wanted));
    Ok(match add {
        Some(c) => (2..=c.fields.len())
            .filter_map(|n| c.id(n, "S").ok().flatten())
            .collect(),
        None => vec![wanted],
    })
}

/// The load sets the case selects, each with its scale (`LOAD` combinations expanded).
fn choose_loads(cards: &[Card], cc: &CaseControl) -> Result<Vec<(i64, f64)>> {
    let wanted = match cc.load {
        Some(id) => id,
        None => {
            let mut all: Vec<i64> = cards
                .iter()
                .filter(|c| matches!(c.name.as_str(), "FORCE" | "MOMENT" | "PLOAD1"))
                .filter_map(|c| c.id(1, "SID").ok().flatten())
                .collect();
            all.sort_unstable();
            all.dedup();
            match all.len() {
                0 | 1 => return Ok(all.into_iter().map(|s| (s, 1.0)).collect()),
                _ => {
                    return fail(format!(
                        "The deck has several load sets ({}) and its case control does not choose one with LOAD = n",
                        all.iter()
                            .map(i64::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        }
    };
    let combination = cards
        .iter()
        .find(|c| c.name == "LOAD" && c.id(1, "SID").ok().flatten() == Some(wanted));
    let Some(c) = combination else {
        return Ok(vec![(wanted, 1.0)]);
    };
    let overall = c.real(2, "S")?.unwrap_or(1.0);
    let mut out = Vec::new();
    let mut n = 3;
    while n < c.fields.len() {
        if let (Some(si), Some(li)) = (c.real(n, "Si")?, c.id(n + 1, "Li")?) {
            out.push((li, overall * si));
        }
        n += 2;
    }
    Ok(out)
}

/// How deep `INCLUDE`s may nest, and how much text a deck and its includes may add up to.
const MAX_INCLUDE_DEPTH: usize = 8;
const MAX_DECK_BYTES: usize = 256 * 1024 * 1024;

/// The text of a file with its `INCLUDE 'name'` (Nastran) or `*INCLUDE, INPUT=name` (Abaqus)
/// lines replaced by the files they name, found beside the including file.
fn inline_includes(
    path: &std::path::Path,
    depth: usize,
    total: &mut usize,
    abaqus: bool,
) -> Result<String> {
    if depth > MAX_INCLUDE_DEPTH {
        return fail(format!("{}: the includes nest too deeply", path.display()));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| Error::Invalid(format!("Cannot read {}: {e}", path.display())))?;
    *total = total.saturating_add(bytes.len());
    if *total > MAX_DECK_BYTES {
        return fail("The deck and its includes are too large");
    }
    let text = String::from_utf8_lossy(&bytes);
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        let target = if abaqus {
            upper
                .starts_with("*INCLUDE")
                .then(|| {
                    trimmed.split(',').skip(1).find_map(|p| {
                        let (k, v) = p.split_once('=')?;
                        k.trim()
                            .eq_ignore_ascii_case("INPUT")
                            .then(|| v.trim().to_owned())
                    })
                })
                .flatten()
        } else {
            upper.starts_with("INCLUDE").then(|| {
                trimmed["INCLUDE".len()..]
                    .trim()
                    .trim_matches(|c| c == '\'' || c == '"')
                    .to_owned()
            })
        };
        match target {
            Some(name) if !name.is_empty() => {
                let child = dir.join(name.replace('\\', "/"));
                out.push_str(&inline_includes(&child, depth + 1, total, abaqus)?);
                out.push('\n');
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    Ok(out)
}

/// The foreign formats a model can be opened from and saved to, told apart by the extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// MSC/NX Nastran bulk data: `.bdf`, `.nas`, `.dat`, `.blk`.
    Nastran,
    /// Abaqus input: `.inp`.
    Abaqus,
}

impl Format {
    /// The format a file name says, if it is one of these.
    pub fn of(path: &std::path::Path) -> Option<Format> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "bdf" | "nas" | "dat" | "blk" => Some(Format::Nastran),
            "inp" => Some(Format::Abaqus),
            _ => None,
        }
    }

    /// The model as a deck of this format.
    pub fn write(self, model: &Model) -> Result<String> {
        match self {
            Format::Nastran => write_nastran(model),
            Format::Abaqus => write_abaqus(model),
        }
    }

    /// A space frame as a deck of this format (Nastran only).
    pub fn write_space(self, model: &crate::space::SpaceModel) -> Result<String> {
        match self {
            Format::Nastran => write_nastran_space(model),
            Format::Abaqus => fail("Space frames cannot be written to an Abaqus file yet"),
        }
    }

    /// A deck on disk, with its includes, as a model.
    pub fn read_file(self, path: &std::path::Path) -> Result<Imported> {
        match self {
            Format::Nastran => read_nastran_file(path),
            Format::Abaqus => read_abaqus_file(path),
        }
    }
}

/// A model read from a deck: plane or in three dimensions.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    /// A plane frame.
    Plane(Imported),
    /// A space frame.
    Space(ImportedSpace),
}

/// Whether a Nastran deck has a grid out of the x-y plane.
fn is_three_dimensional(text: &str) -> bool {
    cards(text).is_ok_and(|(cards, _)| {
        cards.iter().filter(|c| c.name == "GRID").any(|c| {
            c.real(5, "X3")
                .ok()
                .flatten()
                .is_some_and(|z| z.abs() > 1e-9)
        })
    })
}

/// Reads a Nastran deck as a plane frame, or as a space frame when a grid is out of the plane.
pub fn read_nastran_any(text: &str) -> Result<Parsed> {
    if is_three_dimensional(text) {
        read_nastran_space(text).map(Parsed::Space)
    } else {
        read_nastran(text).map(Parsed::Plane)
    }
}

impl Format {
    /// A deck on disk, with its includes, as a plane or a space model.
    pub fn read_file_any(self, path: &std::path::Path) -> Result<Parsed> {
        match self {
            Format::Nastran => read_nastran_any(&inline_includes(path, 0, &mut 0, false)?),
            Format::Abaqus => read_abaqus_file(path).map(Parsed::Plane),
        }
    }
}

/// A foreign deck as the text of a model, with what the import left out as `#` comment lines on
/// top, so that nothing is lost without showing.
pub fn import_as_text(format: Format, path: &std::path::Path) -> Result<String> {
    let (notes, body) = match format.read_file_any(path)? {
        Parsed::Plane(i) => (i.notes, crate::text::to_text(&i.model)),
        Parsed::Space(i) => (i.notes, crate::space_text::space_to_text(&i.model)),
    };
    let mut text = String::new();
    for note in &notes {
        text.push_str("# Import: ");
        text.push_str(note);
        text.push('\n');
    }
    text.push_str(&body);
    Ok(text)
}

/// Reads a Nastran deck from a file, following its `INCLUDE`s.
pub fn read_nastran_file(path: &std::path::Path) -> Result<Imported> {
    read_nastran(&inline_includes(path, 0, &mut 0, false)?)
}

/// Reads an Abaqus input file, following its `*INCLUDE`s.
pub fn read_abaqus_file(path: &std::path::Path) -> Result<Imported> {
    read_abaqus(&inline_includes(path, 0, &mut 0, true)?)
}

/// The `MAT1` cards: the materials and the index of each by identifier.
fn read_materials(cards: &[Card]) -> Result<(Vec<Material>, HashMap<i64, usize>)> {
    let mut library: Vec<Material> = Vec::new();
    let mut ids: HashMap<i64, usize> = HashMap::new();
    for card in cards.iter().filter(|c| c.name == "MAT1") {
        let id = card.need_id(1, "MID")?;
        let (e, g, nu) = (card.real(2, "E")?, card.real(3, "G")?, card.real(4, "NU")?);
        let (e, nu) = match (e, g, nu) {
            (Some(e), _, Some(nu)) => (e, nu),
            (Some(e), Some(g), None) if g > 0.0 => (e, e / (2.0 * g) - 1.0),
            (None, Some(g), Some(nu)) => (2.0 * g * (1.0 + nu), nu),
            (Some(e), None, None) => (e, 0.3),
            _ => {
                return fail_at(card.line, format!("MAT1 {id} needs E and NU, or E and G"));
            }
        };
        ids.insert(id, library.len());
        library.push(Material {
            name: format!("MAT1_{id}"),
            e,
            fy: 0.0,
            density: card.real(5, "RHO")?.unwrap_or(0.0),
            nu,
        });
    }
    Ok((library, ids))
}

/// A bar property: material, area, `I1`, `I2`, `J` and whether it is a rod.
struct Prop {
    material: i64,
    a: f64,
    i1: f64,
    i2: f64,
    j: f64,
    rod: bool,
}

/// Area, `I1` (about the element z axis), `I2` and torsion constant of a library section, from
/// its dimensions (`ROD`: r; `TUBE`: outer and inner radius; `BAR`: width along y and height
/// along z; `BOX`: width, height, vertical and horizontal wall thickness).
fn section_properties(kind: &str, dim: &[f64]) -> (f64, f64, f64, f64) {
    let d = |n: usize| dim.get(n).copied().unwrap_or(0.0);
    let pi = std::f64::consts::PI;
    match kind {
        "ROD" => {
            let r = d(0);
            (
                pi * r * r,
                pi * r.powi(4) / 4.0,
                pi * r.powi(4) / 4.0,
                pi * r.powi(4) / 2.0,
            )
        }
        "TUBE" => {
            let (r, q) = (d(0), d(1));
            let i = pi * (r.powi(4) - q.powi(4)) / 4.0;
            (pi * (r * r - q * q), i, i, 2.0 * i)
        }
        "BAR" => {
            let (b, h) = (d(0), d(1));
            // Torsion of a rectangle (Roark): the short side is `s`, the long one `l`.
            let (s, l) = (b.min(h), b.max(h));
            let j = if l > 0.0 {
                l * s.powi(3)
                    * (1.0 / 3.0 - 0.21 * (s / l) * (1.0 - s.powi(4) / (12.0 * l.powi(4))))
            } else {
                0.0
            };
            (b * h, h * b.powi(3) / 12.0, b * h.powi(3) / 12.0, j)
        }
        _ => {
            let (b, h, tw, tf) = (d(0), d(1), d(2), d(3));
            let (bi, hi) = (b - 2.0 * tw, h - 2.0 * tf);
            // Bredt: J = 4 Am² / ∮ ds/t along the wall's mid-line.
            let (am, walls) = (
                (b - tw) * (h - tf),
                2.0 * (b - tw) / tf + 2.0 * (h - tf) / tw,
            );
            let j = if walls.is_finite() && walls > 0.0 {
                4.0 * am * am / walls
            } else {
                0.0
            };
            (
                b * h - bi * hi,
                (h * b.powi(3) - hi * bi.powi(3)) / 12.0,
                (b * h.powi(3) - bi * hi.powi(3)) / 12.0,
                j,
            )
        }
    }
}

/// The bar properties by identifier, and the names of the other property cards.
fn read_props(cards: &[Card]) -> Result<(HashMap<i64, Prop>, HashMap<i64, String>)> {
    let mut props: HashMap<i64, Prop> = HashMap::new();
    let mut other_props: HashMap<i64, String> = HashMap::new();
    for card in cards {
        if card.name.starts_with("PB")
            && !matches!(card.name.as_str(), "PBAR" | "PBEAM" | "PBARL" | "PBEAML")
            && let Ok(Some(id)) = card.id(1, "PID")
        {
            other_props.insert(id, card.name.clone());
        }
        match card.name.as_str() {
            "PBAR" => {
                let id = card.need_id(1, "PID")?;
                props.insert(
                    id,
                    Prop {
                        material: card.need_id(2, "MID")?,
                        a: card.need(3, "A")?,
                        i1: card.real(4, "I1")?.unwrap_or(0.0),
                        i2: card.real(5, "I2")?.unwrap_or(0.0),
                        j: card.real(6, "J")?.unwrap_or(0.0),
                        rod: false,
                    },
                );
            }
            "PBEAM" => {
                let id = card.need_id(1, "PID")?;
                let (a, i1, i2, j) = (
                    card.need(3, "A")?,
                    card.real(4, "I1")?.unwrap_or(0.0),
                    card.real(5, "I2")?.unwrap_or(0.0),
                    card.real(7, "J")?.unwrap_or(0.0),
                );
                // Later stations (after a YES, YESA or NO) must repeat the first one.
                for n in 9..=card.fields.len() {
                    if !matches!(
                        card.text(n).to_ascii_uppercase().as_str(),
                        "YES" | "YESA" | "NO"
                    ) {
                        continue;
                    }
                    for (offset, first) in [(2, a), (3, i1), (4, i2), (6, j)] {
                        if let Some(v) = card.real(n + offset, "station")?
                            && (v - first).abs() > 1e-9 * first.abs().max(v.abs())
                        {
                            return fail_at(
                                card.line,
                                format!(
                                    "PBEAM {id} is tapered: only beams of constant section are supported"
                                ),
                            );
                        }
                    }
                }
                props.insert(
                    id,
                    Prop {
                        material: card.need_id(2, "MID")?,
                        a,
                        i1,
                        i2,
                        j,
                        rod: false,
                    },
                );
            }
            "PBARL" | "PBEAML" => {
                let id = card.need_id(1, "PID")?;
                let kind = card.text(4).to_ascii_uppercase();
                let count = match kind.as_str() {
                    "ROD" => 1,
                    "TUBE" | "BAR" => 2,
                    "BOX" => 4,
                    other => {
                        return fail_at(
                            card.line,
                            format!(
                                "{} {id}: the section type {other} is not supported (ROD, TUBE, BAR and BOX are)",
                                card.name
                            ),
                        );
                    }
                };
                let dims: Vec<f64> = (1..=count)
                    .map(|n| card.need(8 + n, "DIM"))
                    .collect::<Result<_>>()?;
                if card.name == "PBEAML" {
                    // Later stations (SO, X/XB, then the dimensions and NSM) must repeat the first.
                    let mut n = 8 + count + 2;
                    while n + count + 1 < card.fields.len() + 2 {
                        for (k, first) in dims.iter().enumerate() {
                            if let Some(v) = card.real(n + 2 + k, "station")?
                                && (v - first).abs() > 1e-9 * first.abs().max(v.abs())
                            {
                                return fail_at(
                                    card.line,
                                    format!(
                                        "PBEAML {id} is tapered: only beams of constant section are supported"
                                    ),
                                );
                            }
                        }
                        n += count + 3;
                    }
                }
                let (a, i1, i2, j) = section_properties(&kind, &dims);
                props.insert(
                    id,
                    Prop {
                        material: card.need_id(2, "MID")?,
                        a,
                        i1,
                        i2,
                        j,
                        rod: false,
                    },
                );
            }
            "PROD" => {
                let id = card.need_id(1, "PID")?;
                props.insert(
                    id,
                    Prop {
                        material: card.need_id(2, "MID")?,
                        a: card.need(3, "A")?,
                        i1: 0.0,
                        i2: 0.0,
                        j: card.real(4, "J")?.unwrap_or(0.0),
                        rod: true,
                    },
                );
            }
            _ => {}
        }
    }
    Ok((props, other_props))
}

/// Reads a Nastran bulk data deck into a plane model.
pub fn read_nastran(text: &str) -> Result<Imported> {
    let (cards, mut notes) = cards(text)?;
    let mut model = Model::default();
    let mut grid: HashMap<i64, [f64; 3]> = HashMap::new();
    let mut node_of: HashMap<i64, usize> = HashMap::new();
    let mut ignored: Vec<String> = Vec::new();
    let mut estimated = false;
    let control = case_control(text)?;
    let spc_sets = choose_spc(&cards, &control)?;
    let load_sets = choose_loads(&cards, &control)?;
    control_notes(&control, &mut notes);
    // The scale of the load set a card belongs to, or `None` when the case does not use it.
    let scale_of = |sid: Option<i64>| -> Option<f64> {
        let sid = sid?;
        let scales: Vec<f64> = load_sets
            .iter()
            .filter(|(s, _)| *s == sid)
            .map(|(_, k)| *k)
            .collect();
        (!scales.is_empty()).then(|| scales.iter().sum())
    };

    // First the things the others refer to.
    for card in cards.iter().filter(|c| c.name == "GRID") {
        let id = card.need_id(1, "ID")?;
        if card.id(2, "CP")?.is_some_and(|c| c != 0) || card.id(6, "CD")?.is_some_and(|c| c != 0) {
            return fail_at(
                card.line,
                format!("GRID {id}: coordinate systems other than the basic one are not supported"),
            );
        }
        let (x, y) = (card.need(3, "X1")?, card.need(4, "X2")?);
        let z = card.real(5, "X3")?.unwrap_or(0.0);
        if z.abs() > 1e-9 {
            return fail_at(
                card.line,
                format!("GRID {id} is out of the x-y plane: only plane frames are supported"),
            );
        }
        if grid.insert(id, [x, y, 0.0]).is_some() {
            return fail_at(card.line, format!("GRID {id} is defined twice"));
        }
        node_of.insert(id, model.nodes.len());
        model.nodes.push(Node {
            name: id.to_string(),
            x,
            y,
        });
    }
    let (library, material_ids) = read_materials(&cards)?;
    model.materials = library;
    let materials = material_ids;
    // PS (permanent single-point constraints) on GRID cards.
    for card in cards.iter().filter(|c| c.name == "GRID") {
        let id = card.need_id(1, "ID")?;
        let ps = card.text(7).to_owned();
        if ps.is_empty() {
            continue;
        }
        let fixed = components(card, &ps, &mut notes)?;
        if let Some(&node) = node_of.get(&id)
            && fixed.iter().any(|&f| f)
        {
            add_support(&mut model, node, fixed, [0.0; 3]);
        }
    }

    let (props, other_props) = read_props(&cards)?;

    let mut sections: HashMap<(i64, bool), usize> = HashMap::new();
    let mut section_for =
        |model: &mut Model, card: &Card, pid: i64, in_plane: bool| -> Result<(usize, usize)> {
            let Some(p) = props.get(&pid) else {
                let others = other_props.get(&pid).map_or(String::new(), |n| {
                    format!(" (it is a {n}, which is not supported)")
                });
                return fail_at(
                    card.line,
                    format!(
                        "{} refers to the property {pid}, which does not exist{others}",
                        card.name
                    ),
                );
            };
            let Some(&material) = materials.get(&p.material) else {
                return fail_at(
                    card.line,
                    format!(
                        "Property {pid} refers to the material {}, which does not exist",
                        p.material
                    ),
                );
            };
            let key = (pid, in_plane);
            let index = match sections.get(&key) {
                Some(&i) => i,
                None => {
                    let section = if p.rod {
                        bar_section(format!("PROD_{pid}"), p.a)
                    } else {
                        let (plane, cross) = if in_plane { (p.i1, p.i2) } else { (p.i2, p.i1) };
                        if !is_positive(plane) {
                            return fail_at(
                                card.line,
                                format!("PBAR {pid} has no second moment in the plane of bending"),
                            );
                        }
                        estimated = true;
                        estimated_section(format!("PBAR_{pid}"), p.a, plane, cross, p.j)
                    };
                    model.sections.push(section);
                    sections.insert(key, model.sections.len() - 1);
                    model.sections.len() - 1
                }
            };
            Ok((material, index))
        };

    let mut member_of: HashMap<i64, usize> = HashMap::new();
    let mut transverse: HashMap<i64, (bool, [f64; 2])> = HashMap::new();
    for card in &cards {
        match card.name.as_str() {
            "CBAR" | "CBEAM" | "CROD" | "CONROD" => {
                let eid = card.need_id(1, "EID")?;
                let (ga, gb, pid) = if card.name == "CONROD" {
                    (card.need_id(2, "G1")?, card.need_id(3, "G2")?, None)
                } else {
                    (
                        card.need_id(3, "GA")?,
                        card.need_id(4, "GB")?,
                        Some(card.id(2, "PID")?.unwrap_or(eid)),
                    )
                };
                let (Some(&na), Some(&nb)) = (node_of.get(&ga), node_of.get(&gb)) else {
                    return fail_at(
                        card.line,
                        format!("Element {eid} refers to a grid that does not exist"),
                    );
                };
                let (pa, pb) = (grid[&ga], grid[&gb]);
                let mut member = Member {
                    name: eid.to_string(),
                    start: na,
                    end: nb,
                    material: 0,
                    section: 0,
                    kind: Kind::Frame,
                    release_start: false,
                    release_end: false,
                };
                match card.name.as_str() {
                    "CBAR" | "CBEAM" => {
                        let o = orientation(card, pa, pb, &grid)?;
                        let pid = pid.unwrap_or_default();
                        (member.material, member.section) =
                            section_for(&mut model, card, pid, o.in_plane)?;
                        let pins = |n: usize| card.text(n).to_owned();
                        let flag = if o.in_plane { '6' } else { '5' };
                        for (slot, text) in [
                            (&mut member.release_start, pins(9)),
                            (&mut member.release_end, pins(10)),
                        ] {
                            for c in text.chars().filter(|c| !c.is_whitespace()) {
                                if c == flag {
                                    *slot = true;
                                } else if matches!(c, '1' | '2' | '3') {
                                    return fail_at(
                                        card.line,
                                        format!(
                                            "CBAR {eid}: axial and shear releases (pin flags 1-3) are not supported"
                                        ),
                                    );
                                }
                            }
                        }
                        for n in 11..=16 {
                            if card.real(n, "W")?.is_some_and(|w| w != 0.0) {
                                return fail_at(
                                    card.line,
                                    format!("CBAR {eid}: offsets of the ends are not supported"),
                                );
                            }
                        }
                        transverse.insert(eid, (o.in_plane, o.transverse));
                    }
                    "CROD" => {
                        let pid = pid.unwrap_or_default();
                        (member.material, member.section) =
                            section_for(&mut model, card, pid, true)?;
                        member.kind = Kind::Truss;
                    }
                    _ => {
                        let mid = card.need_id(4, "MID")?;
                        let Some(&material) = materials.get(&mid) else {
                            return fail_at(
                                card.line,
                                format!(
                                    "CONROD {eid} refers to the material {mid}, which does not exist"
                                ),
                            );
                        };
                        model
                            .sections
                            .push(bar_section(format!("CONROD_{eid}"), card.need(5, "A")?));
                        member.material = material;
                        member.section = model.sections.len() - 1;
                        member.kind = Kind::Truss;
                    }
                }
                member_of.insert(eid, model.members.len());
                model.members.push(member);
            }
            _ => {}
        }
    }

    for card in &cards {
        let node = |n: usize| -> Result<usize> {
            let g = card.need_id(n, "G")?;
            match node_of.get(&g) {
                Some(&i) => Ok(i),
                None => fail_at(
                    card.line,
                    format!("{} refers to the grid {g}, which does not exist", card.name),
                ),
            }
        };
        match card.name.as_str() {
            "SPC1" => {
                if !card
                    .id(1, "SID")?
                    .is_some_and(|sid| spc_sets.contains(&sid))
                {
                    continue;
                }
                let fixed = components(card, card.text(2), &mut notes)?;
                let mut ids: Vec<i64> = Vec::new();
                let mut thru = false;
                for n in 3..=card.fields.len() {
                    let t = card.text(n);
                    if t.is_empty() {
                        continue;
                    }
                    if t.eq_ignore_ascii_case("THRU") {
                        thru = true;
                        continue;
                    }
                    let id: i64 = t.parse().map_err(|_| Error::Parse {
                        line: card.line,
                        what: format!("SPC1: \"{t}\" is not a grid identifier"),
                    })?;
                    if thru {
                        let from = ids.pop().unwrap_or(id);
                        let mut all: Vec<i64> = grid
                            .keys()
                            .copied()
                            .filter(|g| (from..=id).contains(g))
                            .collect();
                        all.sort_unstable();
                        ids.extend(all);
                        thru = false;
                    } else {
                        ids.push(id);
                    }
                }
                for id in ids {
                    let Some(&n) = node_of.get(&id) else {
                        return fail_at(
                            card.line,
                            format!("SPC1 refers to the grid {id}, which does not exist"),
                        );
                    };
                    add_support(&mut model, n, fixed, [0.0; 3]);
                }
            }
            "SPC" => {
                if !card
                    .id(1, "SID")?
                    .is_some_and(|sid| spc_sets.contains(&sid))
                {
                    continue;
                }
                for base in [2usize, 5] {
                    if card.blank(base) {
                        continue;
                    }
                    let n = node(base)?;
                    let fixed = components(card, card.text(base + 1), &mut notes)?;
                    let d = card.real(base + 2, "D")?.unwrap_or(0.0);
                    let mut value = [0.0; 3];
                    for (k, held) in fixed.iter().enumerate() {
                        if *held {
                            value[k] = d;
                        }
                    }
                    add_support(&mut model, n, fixed, value);
                }
            }
            "FORCE" | "MOMENT" => {
                let Some(k) = scale_of(card.id(1, "SID")?) else {
                    continue;
                };
                if card.id(3, "CID")?.is_some_and(|c| c != 0) {
                    return fail_at(
                        card.line,
                        format!(
                            "{}: loads in a coordinate system other than the basic one are not supported",
                            card.name
                        ),
                    );
                }
                let n = node(2)?;
                let magnitude = card.need(4, "F")? * k;
                let dir = [
                    card.need(5, "N1")?,
                    card.need(6, "N2")?,
                    card.need(7, "N3")?,
                ];
                let mut f = [0.0; 3];
                if card.name == "FORCE" {
                    if dir[2] != 0.0 {
                        return fail_at(
                            card.line,
                            "FORCE has a component along z: only plane frames are supported",
                        );
                    }
                    f = [magnitude * dir[0], magnitude * dir[1], 0.0];
                } else {
                    if dir[0] != 0.0 || dir[1] != 0.0 {
                        return fail_at(
                            card.line,
                            "MOMENT has a component about x or y: only plane frames are supported",
                        );
                    }
                    f[2] = magnitude * dir[2];
                }
                model.node_loads.push(NodeLoad { node: n, f });
            }
            "CONM2" => {
                if card.id(3, "CID")?.is_some_and(|c| c > 0) {
                    return fail_at(card.line, "CONM2: a coordinate system is not supported");
                }
                if (5..=7).any(|n| card.real(n, "X").ok().flatten().is_some_and(|v| v != 0.0)) {
                    return fail_at(card.line, "CONM2: an offset of the mass is not supported");
                }
                model.node_masses.push(NodeMass {
                    node: node(2)?,
                    mass: card.need(4, "M")?,
                });
            }
            "PLOAD1" => {
                let Some(k) = scale_of(card.id(1, "SID")?) else {
                    continue;
                };
                let eid = card.need_id(2, "EID")?;
                let Some(&m) = member_of.get(&eid) else {
                    return fail_at(
                        card.line,
                        format!("PLOAD1 refers to the element {eid}, which is not a bar"),
                    );
                };
                let len = model.member_length(m).unwrap_or(0.0);
                let kind = card.text(3).to_ascii_uppercase();
                let scale = match card.text(4).to_ascii_uppercase().as_str() {
                    "LE" | "" => 1.0,
                    "FR" => len,
                    other => {
                        return fail_at(
                            card.line,
                            format!("PLOAD1: scale {other} is not supported (LE and FR are)"),
                        );
                    }
                };
                let (x1, p1) = (card.need(5, "X1")?, card.need(6, "P1")?);
                let (p1, x2, p2) = (
                    p1 * k,
                    card.real(7, "X2")?,
                    card.real(8, "P2")?.map(|v| v * k),
                );
                let Some(&Member { start, end, .. }) = model.members.get(m) else {
                    continue;
                };
                let (a, b) = (&model.nodes[start], &model.nodes[end]);
                let axis = [(b.x - a.x) / len, (b.y - a.y) / len];
                let left = [-axis[1], axis[0]];
                let sign = match (kind.as_str(), transverse.get(&eid)) {
                    ("FXE", _) => 1.0,
                    // The load along the element axis that lies in the plane of the frame.
                    ("FYE", Some((true, t))) | ("FZE", Some((false, t))) => {
                        t[0] * left[0] + t[1] * left[1]
                    }
                    // The moment about the element axis perpendicular to the plane of the frame.
                    ("MZE", Some((true, t))) => axis[0] * t[1] - axis[1] * t[0],
                    ("MYE", Some((false, t))) => t[0] * axis[1] - t[1] * axis[0],
                    ("FYE" | "FZE" | "MYE" | "MZE", Some(_)) => {
                        return fail_at(
                            card.line,
                            format!("PLOAD1 {kind} acts out of the plane of the frame"),
                        );
                    }
                    _ => {
                        return fail_at(
                            card.line,
                            format!(
                                "PLOAD1: load type {kind} is not supported (FXE, FYE, FZE and MZE are, on bars)"
                            ),
                        );
                    }
                };
                if kind.starts_with('M') {
                    if x2.is_some() {
                        return fail_at(card.line, "PLOAD1: a distributed moment is not supported");
                    }
                    model.member_loads.push(MemberLoad {
                        member: m,
                        kind: LoadKind::Moment {
                            m: sign * p1,
                            a: x1 * scale,
                        },
                    });
                    continue;
                }
                let axial = kind == "FXE";
                let load = match (x2, axial) {
                    (None, false) => LoadKind::Point {
                        p: sign * p1,
                        a: x1 * scale,
                    },
                    (None, true) => LoadKind::AxialPoint {
                        p: p1,
                        a: x1 * scale,
                    },
                    (Some(x2), false) => LoadKind::Distributed {
                        w1: sign * p1,
                        w2: sign * p2.unwrap_or(p1),
                        from: x1 * scale,
                        to: x2 * scale,
                    },
                    (Some(x2), true) => {
                        let q2 = p2.unwrap_or(p1);
                        if (q2 - p1).abs() > 1e-12 * p1.abs().max(q2.abs())
                            || x1 * scale > 1e-9
                            || (x2 * scale - len).abs() > 1e-9
                        {
                            return fail_at(
                                card.line,
                                "PLOAD1 FXE: only a uniform axial load over the whole bar is supported",
                            );
                        }
                        LoadKind::AxialUniform { q: p1 }
                    }
                };
                model.member_loads.push(MemberLoad {
                    member: m,
                    kind: load,
                });
            }
            name => {
                let load_like = name.starts_with("PLOAD")
                    || name.starts_with("GRAV")
                    || name.starts_with("TEMP")
                    || name == "SPCD"
                    || name == "FORCE1"
                    || name == "FORCE2"
                    || name.starts_with("MOMENT")
                    || name.starts_with("RFORCE")
                    || name.starts_with("ACCEL");
                let structural = (name.starts_with('C')
                    && !matches!(name, "CBAR" | "CBEAM" | "CROD" | "CONROD"))
                    || name.starts_with("RBE")
                    || name == "RBAR"
                    || name.starts_with("MPC");
                if load_like || structural {
                    return fail_at(
                        card.line,
                        format!("{name}: this card is not supported and would change the answer"),
                    );
                }
                if !matches!(
                    name,
                    "GRID"
                        | "MAT1"
                        | "CBAR"
                        | "CBEAM"
                        | "CROD"
                        | "CONROD"
                        | "SPC"
                        | "SPC1"
                        | "FORCE"
                        | "MOMENT"
                        | "PLOAD1"
                        | "CONM2"
                        | "PBAR"
                        | "PBEAM"
                        | "PBARL"
                        | "PROD"
                        | "LOAD"
                        | "SPCADD"
                ) && !ignored.contains(&name.to_owned())
                {
                    ignored.push(name.to_owned());
                }
            }
        }
    }
    if !ignored.is_empty() {
        notes.push(format!("Ignored cards: {}", ignored.join(", ")));
    }
    if estimated {
        notes.push(ESTIMATE_NOTE.to_owned());
    }
    notes.push(UNITS_NOTE.to_owned());
    model.title = "Imported from Nastran".to_owned();
    model.validate()?;
    Ok(Imported { model, notes })
}

fn add_support(model: &mut Model, node: usize, fixed: [bool; 3], prescribed: [f64; 3]) {
    if let Some(s) = model.supports.iter_mut().find(|s| s.node == node) {
        for k in 0..3 {
            if fixed[k] {
                s.fixed[k] = true;
                s.prescribed[k] = prescribed[k];
            }
        }
        return;
    }
    model.supports.push(Support {
        node,
        fixed,
        spring: [0.0; 3],
        prescribed: if fixed.iter().any(|&f| f) {
            prescribed
        } else {
            [0.0; 3]
        },
    });
}

/// Writes the model as a Nastran deck in free format.
pub fn write_nastran(model: &Model) -> Result<String> {
    model.validate()?;
    if model
        .supports
        .iter()
        .any(|s| s.spring.iter().any(|&k| k != 0.0))
    {
        return fail("Springs at supports cannot be written to a Nastran deck yet");
    }
    let mut s = String::new();
    let title: String = model.title.chars().filter(|c| !c.is_control()).collect();
    let _ = writeln!(
        s,
        "SOL 101\nCEND\nTITLE = {title}\nSPC = 1\nLOAD = 1\nBEGIN BULK"
    );
    let _ = writeln!(s, "$ Units: N, m, kg, Pa. The plane of the model is x-y.");
    for (k, n) in model.nodes.iter().enumerate() {
        let _ = writeln!(s, "GRID,{},,{},{},0.0", k + 1, real(n.x), real(n.y));
        if n.name != (k + 1).to_string() {
            let _ = writeln!(s, "$ grid {} is node {}", k + 1, n.name);
        }
    }
    for (k, m) in model.materials.iter().enumerate() {
        let g = m.e / (2.0 * (1.0 + m.nu));
        let _ = writeln!(
            s,
            "MAT1,{},{},{},{},{}",
            k + 1,
            real(m.e),
            real(g),
            real(m.nu),
            real(m.density)
        );
    }
    // One property per section and kind of member that uses it.
    let mut props: HashMap<(usize, usize, bool), usize> = HashMap::new();
    let mut lines = String::new();
    for (k, m) in model.members.iter().enumerate() {
        let rod = m.kind == Kind::Truss;
        let key = (m.section, m.material, rod);
        let next = props.len() + 1;
        let pid = *props.entry(key).or_insert_with(|| {
            let c = &model.sections[m.section];
            if rod {
                let _ = writeln!(
                    lines,
                    "PROD,{next},{},{},{}",
                    m.material + 1,
                    real(c.a),
                    real(c.j)
                );
            } else {
                let iy = if c.iy > 0.0 { c.iy } else { c.i };
                let _ = writeln!(
                    lines,
                    "PBAR,{next},{},{},{},{},{}",
                    m.material + 1,
                    real(c.a),
                    real(c.i),
                    real(iy),
                    real(c.j)
                );
            }
            next
        });
        let (a, b) = (m.start + 1, m.end + 1);
        if rod {
            let _ = writeln!(s, "CROD,{},{pid},{a},{b}", k + 1);
        } else {
            let (p, q) = (&model.nodes[m.start], &model.nodes[m.end]);
            let len = model.member_length(k).unwrap_or(1.0);
            let v = [-(q.y - p.y) / len, (q.x - p.x) / len];
            let pins = |on: bool| if on { "6" } else { "" };
            let _ = writeln!(
                s,
                "CBAR,{},{pid},{a},{b},{},{},0.0,GGG\n,{},{}",
                k + 1,
                real(v[0]),
                real(v[1]),
                pins(m.release_start),
                pins(m.release_end)
            );
        }
    }
    s.push_str(&lines);
    for sup in &model.supports {
        let comps: String = ["1", "2", "6"]
            .iter()
            .zip(sup.fixed)
            .filter(|(_, f)| *f)
            .map(|(c, _)| *c)
            .collect();
        if comps.is_empty() {
            continue;
        }
        let settles = sup
            .prescribed
            .iter()
            .zip(sup.fixed)
            .any(|(p, f)| f && *p != 0.0);
        if settles {
            for (c, (held, d)) in ["1", "2", "6"]
                .iter()
                .zip(sup.fixed.iter().zip(sup.prescribed))
            {
                if *held {
                    let _ = writeln!(s, "SPC,1,{},{c},{}", sup.node + 1, real(d));
                }
            }
        } else {
            let _ = writeln!(s, "SPC1,1,{comps},{}", sup.node + 1);
        }
    }
    for (k, mass) in model.node_masses.iter().enumerate() {
        let _ = writeln!(
            s,
            "CONM2,{},{},,{}",
            1_000_000 + k,
            mass.node + 1,
            real(mass.mass)
        );
    }
    for l in &model.node_loads {
        let n = l.node + 1;
        if l.f[0] != 0.0 || l.f[1] != 0.0 {
            let f = l.f[0].hypot(l.f[1]);
            let _ = writeln!(
                s,
                "FORCE,1,{n},0,{},{},{},0.0",
                real(f),
                real(l.f[0] / f),
                real(l.f[1] / f)
            );
        }
        if l.f[2] != 0.0 {
            let _ = writeln!(s, "MOMENT,1,{n},0,{},0.0,0.0,1.0", real(l.f[2]));
        }
    }
    for l in &model.member_loads {
        let eid = l.member + 1;
        let len = model.member_length(l.member).unwrap_or(0.0);
        match l.kind {
            LoadKind::Distributed { w1, w2, from, to } => {
                let _ = writeln!(
                    s,
                    "PLOAD1,1,{eid},FYE,LE,{},{},{},{}",
                    real(from),
                    real(w1),
                    real(to),
                    real(w2)
                );
            }
            LoadKind::Point { p, a } => {
                let _ = writeln!(s, "PLOAD1,1,{eid},FYE,LE,{},{}", real(a), real(p));
            }
            LoadKind::AxialUniform { q } => {
                let _ = writeln!(
                    s,
                    "PLOAD1,1,{eid},FXE,LE,0.0,{},{},{}",
                    real(q),
                    real(len),
                    real(q)
                );
            }
            LoadKind::AxialPoint { p, a } => {
                let _ = writeln!(s, "PLOAD1,1,{eid},FXE,LE,{},{}", real(a), real(p));
            }
            LoadKind::Moment { m, a } => {
                let _ = writeln!(s, "PLOAD1,1,{eid},MZE,LE,{},{}", real(a), real(m));
            }
        }
    }
    s.push_str("ENDDATA\n");
    Ok(s)
}

// ----------------------------------------------------------------- Abaqus ----

/// A keyword line: its upper-case name and its parameters.
struct Keyword {
    name: String,
    params: Vec<(String, String)>,
    data: Vec<(usize, Vec<String>)>,
    line: usize,
}

impl Keyword {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
    fn flag(&self, key: &str) -> bool {
        self.params.iter().any(|(k, _)| k == key)
    }
}

fn keywords(text: &str) -> Vec<Keyword> {
    let mut out: Vec<Keyword> = Vec::new();
    let mut carry: Option<(usize, String)> = None;
    for (k, raw) in text.lines().enumerate() {
        let line = k + 1;
        let t = raw.trim();
        if t.is_empty() || t.starts_with("**") {
            continue;
        }
        if let Some(rest) = t.strip_prefix('*') {
            carry = None;
            let mut parts = rest.split(',').map(str::trim);
            let name = parts.next().unwrap_or("").to_ascii_uppercase();
            let params = parts
                .filter(|p| !p.is_empty())
                .map(|p| match p.split_once('=') {
                    Some((a, b)) => (a.trim().to_ascii_uppercase(), b.trim().to_owned()),
                    None => (p.to_ascii_uppercase(), String::new()),
                })
                .collect();
            out.push(Keyword {
                name,
                params,
                data: Vec::new(),
                line,
            });
            continue;
        }
        let Some(current) = out.last_mut() else {
            continue;
        };
        // A line ending in a comma goes on to the next one.
        let (start, mut text) = match carry.take() {
            Some((l, s)) => (l, s),
            None => (line, String::new()),
        };
        text.push_str(t);
        if t.ends_with(',') {
            carry = Some((start, text));
            continue;
        }
        current.data.push((
            start,
            text.split(',').map(|s| s.trim().to_owned()).collect(),
        ));
    }
    out
}

fn abaqus_number(line: usize, what: &str, text: &str) -> Result<f64> {
    match text.trim().replace(['D', 'd'], "E").parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => fail_at(line, format!("{what} must be a number, got \"{text}\"")),
    }
}

fn abaqus_int(line: usize, what: &str, text: &str) -> Result<i64> {
    match text.trim().parse::<i64>() {
        Ok(v) => Ok(v),
        Err(_) => fail_at(line, format!("{what} must be an integer, got \"{text}\"")),
    }
}

/// Reads an Abaqus input deck into a plane model.
pub fn read_abaqus(text: &str) -> Result<Imported> {
    let words = keywords(text);
    let mut model = Model::default();
    let mut notes: Vec<String> = Vec::new();
    let mut ignored: Vec<String> = Vec::new();
    let mut node_of: HashMap<i64, usize> = HashMap::new();
    let mut nsets: HashMap<String, Vec<i64>> = HashMap::new();
    let mut elsets: HashMap<String, Vec<i64>> = HashMap::new();
    // (element id, nodes, type)
    let mut elements: Vec<(i64, Vec<i64>, String, usize)> = Vec::new();
    // material name → (E, nu, rho)
    let mut mats: HashMap<String, (f64, f64, f64)> = HashMap::new();

    let set_members =
        |kind: &str, w: &Keyword, sets: &mut HashMap<String, Vec<i64>>| -> Result<()> {
            let Some(name) = w.param(kind) else {
                return fail_at(w.line, format!("*{} needs a name", w.name));
            };
            let mut ids: Vec<i64> = Vec::new();
            for (line, row) in &w.data {
                if w.flag("GENERATE") {
                    let from =
                        abaqus_int(*line, "the first of a range", row.first().map_or("", |s| s))?;
                    let to =
                        abaqus_int(*line, "the last of a range", row.get(1).map_or("", |s| s))?;
                    let step = match row.get(2) {
                        Some(s) if !s.is_empty() => abaqus_int(*line, "the step of a range", s)?,
                        _ => 1,
                    };
                    if step <= 0 || to < from || (to - from) / step > 100_000 {
                        return fail_at(*line, "A range of a set must go up with a positive step");
                    }
                    let mut v = from;
                    while v <= to {
                        ids.push(v);
                        v += step;
                    }
                } else {
                    for item in row.iter().filter(|s| !s.is_empty()) {
                        match item.parse::<i64>() {
                            Ok(v) => ids.push(v),
                            Err(_) => match sets.get(&item.to_ascii_uppercase()) {
                                Some(members) => ids.extend(members.iter().copied()),
                                None => {
                                    return fail_at(
                                        *line,
                                        format!("\"{item}\" is neither an identifier nor a set"),
                                    );
                                }
                            },
                        }
                    }
                }
            }
            sets.entry(name.to_ascii_uppercase())
                .or_default()
                .extend(ids);
            Ok(())
        };

    let mut current_material = String::new();
    for w in &words {
        match w.name.as_str() {
            "NODE" => {
                for (line, row) in &w.data {
                    let id = abaqus_int(*line, "A node identifier", row.first().map_or("", |s| s))?;
                    let x = abaqus_number(*line, "x", row.get(1).map_or("", |s| s))?;
                    let y = abaqus_number(*line, "y", row.get(2).map_or("0", |s| s))?;
                    if let Some(z) = row.get(3).filter(|s| !s.is_empty())
                        && abaqus_number(*line, "z", z)?.abs() > 1e-9
                    {
                        return fail_at(
                            *line,
                            format!(
                                "Node {id} is out of the x-y plane: only plane frames are supported"
                            ),
                        );
                    }
                    if node_of.insert(id, model.nodes.len()).is_some() {
                        return fail_at(*line, format!("Node {id} is defined twice"));
                    }
                    model.nodes.push(Node {
                        name: id.to_string(),
                        x,
                        y,
                    });
                }
            }
            "ELEMENT" => {
                let kind = w.param("TYPE").unwrap_or("").to_ascii_uppercase();
                if !matches!(kind.as_str(), "B21" | "T2D2" | "MASS") {
                    return fail_at(
                        w.line,
                        format!(
                            "Elements of type {kind} are not supported (B21, T2D2 and MASS are)"
                        ),
                    );
                }
                let set = w.param("ELSET").map(str::to_ascii_uppercase);
                for (line, row) in &w.data {
                    let ids: Result<Vec<i64>> = row
                        .iter()
                        .filter(|s| !s.is_empty())
                        .map(|s| abaqus_int(*line, "An element or node identifier", s))
                        .collect();
                    let ids = ids?;
                    let Some((&eid, nodes)) = ids.split_first() else {
                        continue;
                    };
                    let want = if kind == "MASS" { 1 } else { 2 };
                    if nodes.len() != want {
                        return fail_at(
                            *line,
                            format!(
                                "A {kind} element has {want} node(s), element {eid} has {}",
                                nodes.len()
                            ),
                        );
                    }
                    elements.push((eid, nodes.to_vec(), kind.clone(), *line));
                    if let Some(name) = &set {
                        elsets.entry(name.clone()).or_default().push(eid);
                    }
                }
            }
            "NSET" => set_members("NSET", w, &mut nsets)?,
            "ELSET" => set_members("ELSET", w, &mut elsets)?,
            "MATERIAL" => {
                current_material = w.param("NAME").unwrap_or("").to_ascii_uppercase();
                mats.entry(current_material.clone())
                    .or_insert((0.0, 0.3, 0.0));
            }
            "ELASTIC" => {
                if let Some(t) = w.param("TYPE")
                    && !t.eq_ignore_ascii_case("ISOTROPIC")
                {
                    return fail_at(w.line, format!("*ELASTIC, TYPE={t} is not supported"));
                }
                if let Some((line, row)) = w.data.first() {
                    let e = abaqus_number(*line, "Young's modulus", row.first().map_or("", |s| s))?;
                    let nu = match row.get(1) {
                        Some(s) if !s.is_empty() => abaqus_number(*line, "Poisson's ratio", s)?,
                        _ => 0.0,
                    };
                    let entry = mats
                        .entry(current_material.clone())
                        .or_insert((0.0, 0.3, 0.0));
                    entry.0 = e;
                    entry.1 = nu;
                }
            }
            "DENSITY" => {
                if let Some((line, row)) = w.data.first() {
                    let rho = abaqus_number(*line, "the density", row.first().map_or("", |s| s))?;
                    mats.entry(current_material.clone())
                        .or_insert((0.0, 0.3, 0.0))
                        .2 = rho;
                }
            }
            _ => {}
        }
    }

    // Sections per element set.
    struct Assigned {
        material: usize,
        section: usize,
        truss: bool,
    }
    let mut assigned: HashMap<i64, Assigned> = HashMap::new();
    let mut estimated = false;
    let mut material_index: HashMap<String, usize> = HashMap::new();
    let mut material_for = |model: &mut Model, name: &str, e: f64, nu: f64, rho: f64| -> usize {
        let key = format!("{name}|{e}|{nu}|{rho}");
        *material_index.entry(key).or_insert_with(|| {
            model.materials.push(Material {
                name: if name.is_empty() {
                    format!("E{}", model.materials.len() + 1)
                } else {
                    name.to_owned()
                },
                e,
                fy: 0.0,
                density: rho,
                nu,
            });
            model.materials.len() - 1
        })
    };
    for w in &words {
        let general = w.name == "BEAM GENERAL SECTION";
        if !(general || w.name == "SOLID SECTION") {
            if matches!(
                w.name.as_str(),
                "BEAM SECTION" | "SHELL SECTION" | "MEMBRANE SECTION"
            ) {
                return fail_at(
                    w.line,
                    format!(
                        "*{} is not supported (use *BEAM GENERAL SECTION or *SOLID SECTION)",
                        w.name
                    ),
                );
            }
            continue;
        }
        if general
            && !w
                .param("SECTION")
                .unwrap_or("GENERAL")
                .eq_ignore_ascii_case("GENERAL")
        {
            return fail_at(
                w.line,
                "Only *BEAM GENERAL SECTION, SECTION=GENERAL is supported",
            );
        }
        let Some(set) = w.param("ELSET") else {
            return fail_at(w.line, format!("*{} needs ELSET", w.name));
        };
        let Some(ids) = elsets.get(&set.to_ascii_uppercase()) else {
            return fail_at(
                w.line,
                format!(
                    "*{} refers to the element set {set}, which does not exist",
                    w.name
                ),
            );
        };
        let (mut material, section) = if general {
            let Some((line, row)) = w.data.first() else {
                return fail_at(w.line, "*BEAM GENERAL SECTION has no data");
            };
            let num = |n: usize, what: &str| -> Result<f64> {
                match row.get(n) {
                    Some(s) if !s.is_empty() => abaqus_number(*line, what, s),
                    _ => Ok(0.0),
                }
            };
            let (a, i11, i12, i22, j) = (
                num(0, "A")?,
                num(1, "I11")?,
                num(2, "I12")?,
                num(3, "I22")?,
                num(4, "J")?,
            );
            if i12 != 0.0 {
                return fail_at(*line, "A section with I12 other than zero is not supported");
            }
            if !(a > 0.0 && i11 > 0.0) {
                return fail_at(*line, "A beam section needs a positive area and I11");
            }
            if let Some((l2, dir)) = w.data.get(1) {
                let d: Vec<f64> = dir
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| abaqus_number(*l2, "a direction", s))
                    .collect::<Result<_>>()?;
                if !d.is_empty()
                    && !(d.len() == 3
                        && d[0].abs() < 1e-9
                        && d[1].abs() < 1e-9
                        && (d[2] + 1.0).abs() < 1e-9)
                {
                    return fail_at(
                        *l2,
                        "The first section axis of a planar beam must be (0, 0, -1)",
                    );
                }
            }
            estimated = true;
            model
                .sections
                .push(estimated_section(set.to_string(), a, i11, i22, j));
            let m = if let Some((l3, row3)) = w.data.get(2) {
                let e = abaqus_number(*l3, "E", row3.first().map_or("", |s| s))?;
                let g = match row3.get(1) {
                    Some(s) if !s.is_empty() => abaqus_number(*l3, "G", s)?,
                    _ => 0.0,
                };
                let nu = if g > 0.0 { e / (2.0 * g) - 1.0 } else { 0.3 };
                let rho = w
                    .param("DENSITY")
                    .map_or(Ok(0.0), |d| abaqus_number(w.line, "DENSITY", d))?;
                Some(material_for(&mut model, set, e, nu, rho))
            } else {
                None
            };
            (m, model.sections.len() - 1)
        } else {
            let Some((line, row)) = w.data.first() else {
                return fail_at(w.line, "*SOLID SECTION has no data");
            };
            let a = match row.first() {
                Some(s) if !s.is_empty() => abaqus_number(*line, "the area", s)?,
                _ => 1.0,
            };
            if !is_positive(a) {
                return fail_at(*line, "A section needs a positive area");
            }
            model.sections.push(bar_section(set.to_string(), a));
            (None, model.sections.len() - 1)
        };
        if material.is_none() {
            let Some(name) = w.param("MATERIAL") else {
                return fail_at(w.line, format!("*{} of {set} gives no material", w.name));
            };
            let Some(&(e, nu, rho)) = mats.get(&name.to_ascii_uppercase()) else {
                return fail_at(w.line, format!("The material {name} does not exist"));
            };
            if !is_positive(e) {
                return fail_at(w.line, format!("The material {name} has no *ELASTIC data"));
            }
            material = Some(material_for(&mut model, name, e, nu, rho));
        }
        let Some(material) = material else { continue };
        for &id in ids {
            assigned.insert(
                id,
                Assigned {
                    material,
                    section,
                    truss: !general,
                },
            );
        }
    }

    let mut member_of: HashMap<i64, usize> = HashMap::new();
    let mut mass_sets: HashMap<String, f64> = HashMap::new();
    for w in &words {
        if w.name == "MASS"
            && let (Some(set), Some((line, row))) = (w.param("ELSET"), w.data.first())
        {
            mass_sets.insert(
                set.to_ascii_uppercase(),
                abaqus_number(*line, "the mass", row.first().map_or("", |s| s))?,
            );
        }
    }
    for (eid, nodes, kind, line) in &elements {
        let node = |id: i64| match node_of.get(&id) {
            Some(&n) => Ok(n),
            None => fail_at(
                *line,
                format!("Element {eid} refers to the node {id}, which does not exist"),
            ),
        };
        if kind == "MASS" {
            let set = elsets
                .iter()
                .find(|(_, ids)| ids.contains(eid))
                .map(|(n, _)| n.clone());
            let Some(mass) = set.as_ref().and_then(|s| mass_sets.get(s)) else {
                return fail_at(*line, format!("The mass element {eid} has no *MASS"));
            };
            model.node_masses.push(NodeMass {
                node: node(nodes[0])?,
                mass: *mass,
            });
            continue;
        }
        let Some(a) = assigned.get(eid) else {
            return fail_at(*line, format!("The element {eid} has no section"));
        };
        if (kind == "T2D2") != a.truss {
            return fail_at(
                *line,
                format!("The element {eid} of type {kind} has the wrong kind of section"),
            );
        }
        member_of.insert(*eid, model.members.len());
        model.members.push(Member {
            name: eid.to_string(),
            start: node(nodes[0])?,
            end: node(nodes[1])?,
            material: a.material,
            section: a.section,
            kind: if a.truss { Kind::Truss } else { Kind::Frame },
            release_start: false,
            release_end: false,
        });
    }

    let resolve = |line: usize, text: &str| -> Result<Vec<usize>> {
        let ids: Vec<i64> = match text.parse::<i64>() {
            Ok(v) => vec![v],
            Err(_) => match nsets.get(&text.to_ascii_uppercase()) {
                Some(v) => v.clone(),
                None => {
                    return fail_at(line, format!("\"{text}\" is neither a node nor a node set"));
                }
            },
        };
        ids.iter()
            .map(|id| match node_of.get(id) {
                Some(&n) => Ok(n),
                None => fail_at(line, format!("The node {id} does not exist")),
            })
            .collect()
    };
    for w in &words {
        match w.name.as_str() {
            "BOUNDARY" => {
                if w.param("TYPE")
                    .is_some_and(|t| !t.eq_ignore_ascii_case("DISPLACEMENT"))
                {
                    return fail_at(
                        w.line,
                        "*BOUNDARY, TYPE=VELOCITY and the like are not supported",
                    );
                }
                for (line, row) in &w.data {
                    let nodes = resolve(*line, row.first().map_or("", |s| s))?;
                    let Some(first) = row.get(1).filter(|s| !s.is_empty()) else {
                        return fail_at(*line, "A boundary condition needs a degree of freedom");
                    };
                    let named = match first.to_ascii_uppercase().as_str() {
                        "ENCASTRE" => Some([true, true, true]),
                        "PINNED" => Some([true, true, false]),
                        "XSYMM" | "YSYMM" | "ZSYMM" | "XASYMM" | "YASYMM" | "ZASYMM" => {
                            return fail_at(
                                *line,
                                format!(
                                    "The boundary condition {first} is not supported: give the degrees of freedom"
                                ),
                            );
                        }
                        _ => None,
                    };
                    if let Some(fixed) = named {
                        for &n in &nodes {
                            add_support(&mut model, n, fixed, [0.0; 3]);
                        }
                        continue;
                    }
                    let first = abaqus_int(*line, "A degree of freedom", first)?;
                    let last = match row.get(2) {
                        Some(s) if !s.is_empty() => abaqus_int(*line, "A degree of freedom", s)?,
                        _ => first,
                    };
                    let value = match row.get(3) {
                        Some(s) if !s.is_empty() => abaqus_number(*line, "a displacement", s)?,
                        _ => 0.0,
                    };
                    for dof in first..=last {
                        let slot = match dof {
                            1 => 0,
                            2 => 1,
                            6 => 2,
                            3..=5 => {
                                let note = "Out-of-plane degrees of freedom (3, 4 and 5) of the supports are ignored: the model is a plane frame".to_owned();
                                if !notes.contains(&note) {
                                    notes.push(note);
                                }
                                continue;
                            }
                            _ => {
                                return fail_at(
                                    *line,
                                    format!(
                                        "{dof} is not a degree of freedom of a plane beam (1, 2 and 6 are)"
                                    ),
                                );
                            }
                        };
                        let mut fixed = [false; 3];
                        let mut prescribed = [0.0; 3];
                        fixed[slot] = true;
                        prescribed[slot] = value;
                        for &n in &nodes {
                            add_support(&mut model, n, fixed, prescribed);
                        }
                    }
                }
            }
            "CLOAD" => {
                for (line, row) in &w.data {
                    let nodes = resolve(*line, row.first().map_or("", |s| s))?;
                    let dof =
                        abaqus_int(*line, "A degree of freedom", row.get(1).map_or("", |s| s))?;
                    let magnitude = abaqus_number(*line, "a load", row.get(2).map_or("", |s| s))?;
                    let slot = match dof {
                        1 => 0,
                        2 => 1,
                        6 => 2,
                        _ => {
                            return fail_at(
                                *line,
                                format!(
                                    "A load on the degree of freedom {dof} is not supported (1, 2 and 6 are)"
                                ),
                            );
                        }
                    };
                    for &n in &nodes {
                        let mut f = [0.0; 3];
                        f[slot] = magnitude;
                        model.node_loads.push(NodeLoad { node: n, f });
                    }
                }
            }
            "DLOAD" | "DSLOAD" | "TEMPERATURE" | "GRAVITY" | "RELEASE" | "SPRING" | "SPRING1"
            | "SPRING2" | "MPC" | "EQUATION" | "COUPLING" | "RIGID BODY" | "CONNECTOR SECTION" => {
                return fail_at(
                    w.line,
                    format!("*{} is not supported and would change the answer", w.name),
                );
            }
            name => {
                if !matches!(
                    name,
                    "NODE"
                        | "ELEMENT"
                        | "NSET"
                        | "ELSET"
                        | "MATERIAL"
                        | "ELASTIC"
                        | "DENSITY"
                        | "MASS"
                        | "BEAM GENERAL SECTION"
                        | "SOLID SECTION"
                        | "HEADING"
                ) && !ignored.contains(&name.to_owned())
                {
                    ignored.push(name.to_owned());
                }
            }
        }
    }
    if !ignored.is_empty() {
        notes.push(format!("Ignored keywords: {}", ignored.join(", ")));
    }
    if estimated {
        notes.push(ESTIMATE_NOTE.to_owned());
    }
    model.title = words
        .iter()
        .find(|w| w.name == "HEADING")
        .and_then(|w| w.data.first())
        .map(|(_, row)| row.join(", "))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Imported from Abaqus".to_owned());
    model.validate()?;
    Ok(Imported { model, notes })
}

/// Writes the model as an Abaqus input deck.
pub fn write_abaqus(model: &Model) -> Result<String> {
    model.validate()?;
    if !model.member_loads.is_empty() {
        return fail("Loads on members cannot be written to an Abaqus deck yet: put them on nodes");
    }
    if model
        .supports
        .iter()
        .any(|s| s.spring.iter().any(|&k| k != 0.0))
    {
        return fail("Springs at supports cannot be written to an Abaqus deck yet");
    }
    if model
        .members
        .iter()
        .any(|m| m.release_start || m.release_end)
    {
        return fail("Hinges cannot be written to an Abaqus deck yet");
    }
    let g = |v: f64| format!("{v:E}");
    let mut s = String::new();
    let title: String = model
        .title
        .chars()
        .filter(|c| !c.is_control() && *c != ',')
        .collect();
    let _ = writeln!(
        s,
        "*HEADING\n{title}\n** Units: N, m, kg, Pa. The plane of the model is x-y."
    );
    let _ = writeln!(s, "*NODE");
    for (k, n) in model.nodes.iter().enumerate() {
        let _ = writeln!(s, "{}, {}, {}", k + 1, g(n.x), g(n.y));
    }
    // One element set per (section, material, kind) in use.
    let mut sets: Vec<((usize, usize, bool), Vec<usize>)> = Vec::new();
    for (k, m) in model.members.iter().enumerate() {
        let key = (m.section, m.material, m.kind == Kind::Truss);
        match sets.iter_mut().find(|(s, _)| *s == key) {
            Some((_, v)) => v.push(k),
            None => sets.push((key, vec![k])),
        }
    }
    let mut sections = String::new();
    let mut materials = String::new();
    let mut written: Vec<usize> = Vec::new();
    for (n, ((sec, mat, rod), members)) in sets.iter().enumerate() {
        let set = format!("SET{}", n + 1);
        let _ = writeln!(
            s,
            "*ELEMENT, TYPE={}, ELSET={set}",
            if *rod { "T2D2" } else { "B21" }
        );
        for &k in members {
            let m = &model.members[k];
            let _ = writeln!(s, "{}, {}, {}", k + 1, m.start + 1, m.end + 1);
        }
        let c = &model.sections[*sec];
        let mt = &model.materials[*mat];
        if *rod {
            if !written.contains(mat) {
                written.push(*mat);
                let _ = writeln!(
                    materials,
                    "*MATERIAL, NAME=MAT{}\n*ELASTIC\n{}, {}",
                    mat + 1,
                    g(mt.e),
                    g(mt.nu)
                );
                if mt.density > 0.0 {
                    let _ = writeln!(materials, "*DENSITY\n{}", g(mt.density));
                }
            }
            let _ = writeln!(
                sections,
                "*SOLID SECTION, ELSET={set}, MATERIAL=MAT{}\n{}",
                mat + 1,
                g(c.a)
            );
        } else {
            let gm = mt.e / (2.0 * (1.0 + mt.nu));
            let iy = if c.iy > 0.0 { c.iy } else { c.i };
            let density = if mt.density > 0.0 {
                format!(", DENSITY={}", g(mt.density))
            } else {
                String::new()
            };
            let j = if c.j > 0.0 { c.j } else { 0.0 };
            let _ = writeln!(
                sections,
                "*BEAM GENERAL SECTION, ELSET={set}, SECTION=GENERAL{density}\n{}, {}, 0.0, {}, {}\n0.0, 0.0, -1.0\n{}, {}",
                g(c.a),
                g(c.i),
                g(iy),
                g(j),
                g(mt.e),
                g(gm)
            );
        }
    }
    for (k, mass) in model.node_masses.iter().enumerate() {
        let _ = writeln!(
            s,
            "*ELEMENT, TYPE=MASS, ELSET=MASS{}\n{}, {}",
            k + 1,
            1_000_000 + k,
            mass.node + 1
        );
        let _ = writeln!(sections, "*MASS, ELSET=MASS{}\n{}", k + 1, g(mass.mass));
    }
    s.push_str(&materials);
    s.push_str(&sections);
    for sup in &model.supports {
        for (k, dof) in [1, 2, 6].iter().enumerate() {
            if sup.fixed[k] {
                if sup.prescribed[k] != 0.0 {
                    let _ = writeln!(
                        s,
                        "*BOUNDARY\n{}, {dof}, {dof}, {}",
                        sup.node + 1,
                        g(sup.prescribed[k])
                    );
                } else {
                    let _ = writeln!(s, "*BOUNDARY\n{}, {dof}, {dof}", sup.node + 1);
                }
            }
        }
    }
    let _ = writeln!(s, "*STEP\n*STATIC");
    for l in &model.node_loads {
        for (k, dof) in [1, 2, 6].iter().enumerate() {
            if l.f[k] != 0.0 {
                let _ = writeln!(s, "*CLOAD\n{}, {dof}, {}", l.node + 1, g(l.f[k]));
            }
        }
    }
    let _ = writeln!(s, "*END STEP");
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::examples;
    use crate::solver::solve;
    use crate::text::parse;

    const E: f64 = 2.1e11;

    fn close(a: f64, b: f64, rel: f64) {
        assert!(
            (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-12),
            "{a} is not within {rel} of {b}"
        );
    }

    /// A cantilever of 3 m with a 5 kN tip load: delta = P L^3 / (3 E I).
    fn cantilever_deck(vector: &str, moment: &str) -> String {
        format!(
            "SOL 101\nCEND\nSUBCASE 1\n  SPC = 1\n  LOAD = 1\nBEGIN BULK\n\
             PARAM,POST,-1\n\
             GRID,1,,0.0,0.0,0.0\nGRID,2,,3.0,0.0,0.0\n\
             MAT1,1,2.1E11,,0.3,7850.0\n\
             PBAR,1,1,5.0E-3,{moment},1.0E-5,1.0E-5\n\
             CBAR,1,1,1,2,{vector},GGG\n\
             SPC1,1,123456,1\n\
             FORCE,1,2,0,5000.0,0.0,-1.0,0.0\n\
             ENDDATA\n"
        )
    }

    fn beam_i() -> f64 {
        8.0e-6
    }

    #[test]
    fn a_nastran_cantilever_deflects_as_beam_theory_says() {
        let delta = 5000.0 * 27.0 / (3.0 * E * beam_i());
        // The orientation vector in the plane: I1 bends in the plane.
        let deck = cantilever_deck("0.0,1.0,0.0", "8.0E-6");
        let imported = read_nastran(&deck).unwrap();
        let sol = solve(&imported.model).unwrap();
        close(-sol.displacements[1][1], delta, 1e-9);
        // Along z: I2 bends in the plane, and the other moment is the one that does not matter.
        let deck =
            cantilever_deck("0.0,0.0,1.0", "1.0E-5").replace("1.0E-5,1.0E-5\n", "8.0E-6,1.0E-5\n");
        let imported = read_nastran(&deck).unwrap();
        let sol = solve(&imported.model).unwrap();
        close(-sol.displacements[1][1], delta, 1e-9);
        assert!(imported.notes.iter().any(|n| n.contains("PARAM")));
    }

    #[test]
    fn the_fixed_8_column_form_reads_like_the_free_one() {
        // Every field is 8 columns wide, left-aligned, and the short exponent `2.1+11` is used.
        let card = |fields: &[&str]| -> String {
            let mut line: String = fields.iter().map(|f| format!("{f:<8}")).collect();
            line.truncate(line.trim_end().len());
            line + "\n"
        };
        let deck = format!(
            "BEGIN BULK\n{}{}{}{}{}{}{}ENDDATA\n",
            card(&["GRID", "1", "", "0.0", "0.0", "0.0"]),
            card(&["GRID", "2", "", "3.0", "0.0", "0.0"]),
            card(&["MAT1", "1", "2.1+11", "", "0.3", "7850."]),
            card(&["PBAR", "1", "1", "5.-3", "8.0-6", "1.0-5", "1.0-5"]),
            card(&["CBAR", "1", "1", "1", "2", "0.0", "1.0", "0.0"]),
            card(&["SPC1", "1", "123456", "1"]),
            card(&["FORCE", "1", "2", "0", "5000.", "0.0", "-1.0", "0.0"]),
        );
        let deck = deck.as_str();
        let imported = read_nastran(deck).unwrap();
        let sol = solve(&imported.model).unwrap();
        close(
            -sol.displacements[1][1],
            5000.0 * 27.0 / (3.0 * E * beam_i()),
            1e-9,
        );
    }

    #[test]
    fn a_nastran_uniform_load_gives_the_midspan_deflection_of_a_simple_beam() {
        // Two bars of 3 m (L = 6 m), pinned and rolled, w = 8 kN/m down: 5 w L^4 / (384 E I).
        let deck = "\
BEGIN BULK
GRID,1,,0.0,0.0,0.0
GRID,2,,3.0,0.0,0.0
GRID,3,,6.0,0.0,0.0
MAT1,1,2.1E11,,0.3
PBAR,1,1,5.0E-3,8.0E-6,8.0E-6,1.0E-5
CBAR,1,1,1,2,0.0,1.0,0.0
CBAR,2,1,2,3,0.0,1.0,0.0
SPC1,1,12,1
SPC1,1,2,3
PLOAD1,1,1,FYE,FR,0.0,-8000.0,1.0,-8000.0
PLOAD1,1,2,FYE,FR,0.0,-8000.0,1.0,-8000.0
ENDDATA
";
        let imported = read_nastran(deck).unwrap();
        let sol = solve(&imported.model).unwrap();
        let expected = 5.0 * 8000.0 * 6f64.powi(4) / (384.0 * E * beam_i());
        close(-sol.displacements[1][1], expected, 1e-9);
        close(
            sol.reactions.iter().map(|r| r.f[1]).sum::<f64>(),
            8000.0 * 6.0,
            1e-9,
        );
    }

    #[test]
    fn nastran_rods_carry_the_load_of_a_two_bar_truss() {
        // A pin-jointed A-frame: base 4 m, height 1.5 m, apex load 10 kN. Each bar is 2.5 m
        // long with sin = 0.6, so its force is P / (2 sin) = 8333.3 N in compression.
        let deck = "\
BEGIN BULK
GRID,1,,0.0,0.0,0.0
GRID,2,,4.0,0.0,0.0
GRID,3,,2.0,1.5,0.0
MAT1,1,2.1E11,,0.3
PROD,1,1,4.0E-4
CROD,1,1,1,3
CROD,2,1,2,3
SPC1,1,12,1
SPC1,1,12,2
FORCE,1,3,0,10000.0,0.0,-1.0,0.0
ENDDATA
";
        let imported = read_nastran(deck).unwrap();
        let sol = solve(&imported.model).unwrap();
        for r in &sol.members {
            close(r.end_forces[3].abs(), 10_000.0 / 1.2, 1e-9);
        }
        close(sol.reactions[0].f[1], 5000.0, 1e-9);
    }

    #[test]
    fn what_would_change_the_answer_is_refused_by_name() {
        let head = "BEGIN BULK\nGRID,1,,0.0,0.0,0.0\nGRID,2,,1.0,0.0,0.0\n";
        for (card, name) in [
            ("CQUAD4,1,1,1,2,2,1\n", "CQUAD4"),
            ("PLOAD2,1,100.0,1\n", "PLOAD2"),
            ("GRAV,1,0,9.81,0.0,0.0,-1.0\n", "GRAV"),
            ("RBE2,1,1,123456,2\n", "RBE2"),
            ("TEMP,1,1,20.0\n", "TEMP"),
        ] {
            let e = read_nastran(&format!("{head}{card}ENDDATA\n")).unwrap_err();
            assert!(e.to_string().contains(name), "{e}");
        }
        // A point out of the plane, and a force along z.
        assert!(read_nastran("BEGIN BULK\nGRID,1,,0.0,0.0,1.0\nENDDATA\n").is_err());
        let deck = "BEGIN BULK\nGRID,1,,0.0,0.0,0.0\nGRID,2,,1.0,0.0,0.0\nFORCE,1,2,0,1.0,0.0,0.0,1.0\nENDDATA\n";
        assert!(read_nastran(deck).is_err());
        // A bar that refers to a grid that does not exist.
        let deck = "BEGIN BULK\nGRID,1,,0.0,0.0,0.0\nMAT1,1,2.1E11,,0.3\nPROD,1,1,1.0E-3\nCROD,1,1,1,9\nENDDATA\n";
        assert!(
            read_nastran(deck)
                .unwrap_err()
                .to_string()
                .contains("does not exist")
        );
    }

    /// Two models give the same displacements and reactions.
    fn same_answers(a: &Model, b: &Model) {
        let (sa, sb) = (solve(a).unwrap(), solve(b).unwrap());
        assert_eq!(sa.displacements.len(), sb.displacements.len());
        let scale = sa
            .displacements
            .iter()
            .flat_map(|d| d.iter())
            .fold(0.0f64, |m, v| m.max(v.abs()));
        for (x, y) in sa.displacements.iter().zip(&sb.displacements) {
            for k in 0..3 {
                assert!(
                    (x[k] - y[k]).abs() <= 1e-9 * scale.max(1e-12),
                    "{x:?} vs {y:?}"
                );
            }
        }
        let (fa, fb): (f64, f64) = (
            sa.reactions.iter().map(|r| r.f[1].abs()).sum(),
            sb.reactions.iter().map(|r| r.f[1].abs()).sum(),
        );
        close(fa, fb, 1e-9);
    }

    #[test]
    fn nastran_decks_round_trip_every_example() {
        for id in [
            "simple",
            "cantilever",
            "continuous",
            "gerber",
            "fixed",
            "portal",
            "truss",
            "settlement",
        ] {
            let model = parse(examples::find(id).unwrap().text).unwrap();
            let deck = match write_nastran(&model) {
                Ok(d) => d,
                Err(e) => panic!("{id}: {e}"),
            };
            let back = match read_nastran(&deck) {
                Ok(b) => b,
                Err(e) => panic!("{id}: {e}\n{deck}"),
            };
            assert_eq!(back.model.members.len(), model.members.len(), "{id}");
            same_answers(&model, &back.model);
        }
    }

    #[test]
    fn nastran_keeps_masses_and_hinges() {
        let mut model = parse(examples::find("gerber").unwrap().text).unwrap();
        model.node_masses.push(NodeMass {
            node: 1,
            mass: 1200.0,
        });
        let back = read_nastran(&write_nastran(&model).unwrap()).unwrap().model;
        assert_eq!(back.node_masses, model.node_masses);
        let hinges = |m: &Model| {
            m.members
                .iter()
                .map(|k| (k.release_start, k.release_end))
                .collect::<Vec<_>>()
        };
        assert_eq!(hinges(&back), hinges(&model));
    }

    #[test]
    fn a_nastran_model_can_not_leave_with_a_spring() {
        let mut model = parse(examples::find("cantilever").unwrap().text).unwrap();
        model.supports[0].spring = [1e6, 0.0, 0.0];
        assert!(write_nastran(&model).is_err());
    }

    const ABAQUS_CANTILEVER: &str = "\
*HEADING
Cantilever
*NODE
1, 0.0, 0.0
2, 3.0, 0.0
*ELEMENT, TYPE=B21, ELSET=BEAM
1, 1, 2
*NSET, NSET=ROOT
1
*BEAM GENERAL SECTION, ELSET=BEAM, SECTION=GENERAL, DENSITY=7850.
5.0E-3, 8.0E-6, 0.0, 1.0E-5, 1.0E-5
0.0, 0.0, -1.0
2.1E11, 8.1E10
*BOUNDARY
ROOT, ENCASTRE
*STEP
*STATIC
*CLOAD
2, 2, -5000.0
*END STEP
";

    #[test]
    fn an_abaqus_cantilever_deflects_as_beam_theory_says() {
        let imported = read_abaqus(ABAQUS_CANTILEVER).unwrap();
        let sol = solve(&imported.model).unwrap();
        close(
            -sol.displacements[1][1],
            5000.0 * 27.0 / (3.0 * E * beam_i()),
            1e-9,
        );
        // The density on the section line reaches the material, so the mass can be found.
        assert!(
            imported.model.materials[0].density > 0.0
                || imported.notes.iter().any(|n| n.contains("DENSITY"))
        );
    }

    #[test]
    fn abaqus_decks_round_trip_the_examples_without_member_loads() {
        for id in ["cantilever", "gerber", "portal", "truss", "settlement"] {
            let mut model = parse(examples::find(id).unwrap().text).unwrap();
            model.member_loads.clear();
            let deck = match write_abaqus(&model) {
                Ok(d) => d,
                Err(e) => {
                    // Hinges are the one thing the writer refuses: those examples must say so.
                    assert!(
                        e.to_string().to_lowercase().contains("hinge")
                            || e.to_string().to_lowercase().contains("release"),
                        "{id}: {e}"
                    );
                    continue;
                }
            };
            let back = match read_abaqus(&deck) {
                Ok(b) => b,
                Err(e) => panic!("{id}: {e}\n{deck}"),
            };
            same_answers(&model, &back.model);
        }
    }

    #[test]
    fn abaqus_refuses_what_it_cannot_carry() {
        let with = |extra: &str| format!("{ABAQUS_CANTILEVER}{extra}");
        assert!(read_abaqus(&with("*DLOAD\n1, P, 1.0\n")).is_err());
        assert!(read_abaqus(&ABAQUS_CANTILEVER.replace("B21", "S4R")).is_err());
        assert!(
            read_abaqus(&ABAQUS_CANTILEVER.replace("2, 3.0, 0.0", "2, 3.0, 0.0, 1.0")).is_err()
        );
        assert!(read_abaqus(&ABAQUS_CANTILEVER.replace("2, 2, -5000.0", "9, 2, -5000.0")).is_err());
    }

    #[test]
    fn hostile_decks_never_panic() {
        let cases = [
            "",
            "BEGIN BULK\nGRID\nENDDATA\n",
            "BEGIN BULK\nGRID,1,,1e999,0,0\nENDDATA\n",
            "BEGIN BULK\nCBAR,1,1,1,2\n+\n+\nENDDATA\n",
            "BEGIN BULK\nSPC1,1,123456,1,THRU\nENDDATA\n",
            "*NODE\n1, 0, 0\n1, 1, 1\n",
            "*ELEMENT, TYPE=B21\n1, 1\n",
            "*NSET, NSET=A, GENERATE\n1, 100000000, 1\n",
            "*BOUNDARY\n1, 1, 99\n",
            "*\n**\n*KEYWORD,,,\n",
        ];
        for c in cases {
            let _ = read_nastran(c);
            let _ = read_abaqus(c);
        }
        // Truncations of a good deck never panic.
        let good = write_nastran(&parse(examples::find("portal").unwrap().text).unwrap()).unwrap();
        for n in (0..good.len()).step_by(7) {
            if good.is_char_boundary(n) {
                let _ = read_nastran(&good[..n]);
            }
        }
    }

    fn tip_deflection(load: f64, i: f64) -> f64 {
        load * 27.0 / (3.0 * E * i)
    }

    /// A cantilever along x with the cards that follow `BEGIN BULK`, and a case control.
    fn deck_with(case: &str, bulk: &str) -> String {
        format!(
            "SOL 101\nCEND\n{case}BEGIN BULK\nGRID,1,,0.0,0.0,0.0\nGRID,2,,3.0,0.0,0.0\n\
             MAT1,1,2.1E11,,0.3\nPBAR,1,1,5.0E-3,8.0E-6,8.0E-6,1.0E-5\n\
             CBAR,1,1,1,2,0.0,1.0,0.0\nSPC1,1,123456,1\n{bulk}ENDDATA\n"
        )
    }

    #[test]
    fn large_field_cards_and_tabs_are_read() {
        let big = |fields: &[&str]| -> String {
            let mut s = format!("{:<8}", format!("{}*", fields[0]));
            for (k, f) in fields[1..].iter().enumerate() {
                s += &format!("{f:<16}");
                if k == 3 {
                    s += "\n*       ";
                }
            }
            s.trim_end().to_owned() + "\n"
        };
        let deck = format!(
            "BEGIN BULK\n{}{}MAT1\t1\t2.1+11\t\t0.3\nPBAR\t1\t1\t5.-3\t8.0-6\nCBAR\t1\t1\t1\t2\t0.0\t1.0\t0.0\n\
             SPC1\t1\t123456\t1\nFORCE\t1\t2\t0\t5000.\t0.0\t-1.0\t0.0\nENDDATA\n",
            big(&["GRID", "1", "", "0.0", "0.0", "0.0", ""]),
            big(&["GRID", "2", "", "3.0", "0.0", "0.0", ""]),
        );
        let imported = read_nastran(&deck).unwrap();
        assert_eq!(imported.model.nodes[1].x, 3.0);
        let sol = solve(&imported.model).unwrap();
        close(
            -sol.displacements[1][1],
            tip_deflection(5000.0, beam_i()),
            1e-9,
        );
    }

    #[test]
    fn the_case_control_chooses_the_load_and_constraint_sets() {
        let bulk = "FORCE,1,2,0,5000.0,0.0,-1.0,0.0\nFORCE,2,2,0,10000.0,0.0,-1.0,0.0\n\
                    LOAD,10,1.0,2.0,1,0.5,2\nSPC1,2,1,2\n";
        // 2 x 5 kN + 0.5 x 10 kN = 15 kN; the constraint set 2 is not used.
        let imported = read_nastran(&deck_with("SPC = 1\nLOAD = 10\n", bulk)).unwrap();
        let sol = solve(&imported.model).unwrap();
        close(
            -sol.displacements[1][1],
            tip_deflection(15_000.0, beam_i()),
            1e-9,
        );
        assert_eq!(imported.model.supports.len(), 1);
        // A single load set needs no LOAD card.
        let one = deck_with("", "FORCE,1,2,0,5000.0,0.0,-1.0,0.0\n");
        assert!(read_nastran(&one).is_ok());
        // Several sets with no choice are refused rather than added together.
        let e = read_nastran(&deck_with("SPC = 1\n", bulk))
            .unwrap_err()
            .to_string();
        assert!(e.contains("several load sets"), "{e}");
        // So are the requests that would change the answer.
        let e = read_nastran(&deck_with("SPC = 1\nTEMP(LOAD) = 3\n", bulk))
            .unwrap_err()
            .to_string();
        assert!(e.contains("thermal"), "{e}");
        // Only the first subcase is read, and the notes say so.
        let two = deck_with(
            "SPC = 1\nSUBCASE 1\n  LOAD = 1\nSUBCASE 2\n  LOAD = 2\n",
            bulk,
        );
        let imported = read_nastran(&two).unwrap();
        assert!(imported.notes.iter().any(|n| n.contains("subcases")));
        close(
            -solve(&imported.model).unwrap().displacements[1][1],
            tip_deflection(5000.0, beam_i()),
            1e-9,
        );
    }

    #[test]
    fn section_libraries_and_beams_of_constant_section_are_read() {
        // PBARL BAR 50 x 100 mm, the 50 mm along the element y axis: I1 = h b^3 / 12.
        let (b, h) = (0.05, 0.10);
        let deck = deck_with(
            "",
            "PBARL,2,1,,BAR\n,0.05,0.10,0.0\nCBAR,2,2,2,1,0.0,1.0,0.0\nFORCE,1,2,0,1000.0,0.0,-1.0,0.0\n",
        );
        let model = read_nastran(&deck).unwrap().model;
        close(model.sections[1].a, b * h, 1e-12);
        close(model.sections[1].i, h * b * b * b / 12.0, 1e-12);
        // PBEAM + CBEAM like PBAR + CBAR.
        let deck = deck_with(
            "",
            "PBEAM,3,1,5.0E-3,8.0E-6,8.0E-6,,1.0E-5\nFORCE,1,2,0,5000.0,0.0,-1.0,0.0\n",
        )
        .replace("CBAR,1,1,1,2", "CBEAM,1,3,1,2");
        let sol = solve(&read_nastran(&deck).unwrap().model).unwrap();
        close(
            -sol.displacements[1][1],
            tip_deflection(5000.0, beam_i()),
            1e-9,
        );
        // A tapered PBEAM is refused, as is a section type that is not known.
        let tapered = deck_with(
            "",
            "PBEAM,3,1,5.0E-3,8.0E-6,8.0E-6,,1.0E-5\n,,,,,,,\n,NO,,4.0E-3,8.0E-6,8.0E-6,,1.0E-5\n",
        )
        .replace("CBAR,1,1,1,2", "CBEAM,1,3,1,2");
        assert!(
            read_nastran(&tapered)
                .unwrap_err()
                .to_string()
                .contains("tapered")
        );
        let weird = deck_with(
            "",
            "PBARL,2,1,,HEXA\n,0.05,0.10,0.0\nCBAR,2,2,2,1,0.0,1.0,0.0\n",
        );
        assert!(
            read_nastran(&weird)
                .unwrap_err()
                .to_string()
                .contains("HEXA")
        );
    }

    #[test]
    fn includes_are_followed_when_the_deck_is_a_file_and_refused_when_it_is_text() {
        let dir = std::env::temp_dir().join(format!("vortia-includes-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::write(
            dir.join("parts/loads.blk"),
            "FORCE,1,2,0,5000.0,0.0,-1.0,0.0\n",
        )
        .unwrap();
        let main = deck_with("", "INCLUDE 'parts\\loads.blk'\n");
        std::fs::write(dir.join("main.bdf"), &main).unwrap();
        let imported = read_nastran_file(&dir.join("main.bdf")).unwrap();
        let sol = solve(&imported.model).unwrap();
        close(
            -sol.displacements[1][1],
            tip_deflection(5000.0, beam_i()),
            1e-9,
        );
        assert!(
            read_nastran(&main)
                .unwrap_err()
                .to_string()
                .contains("another file")
        );
        // A file that is not there, and an include that includes itself.
        std::fs::write(dir.join("loop.bdf"), "BEGIN BULK\nINCLUDE 'loop.bdf'\n").unwrap();
        assert!(read_nastran_file(&dir.join("loop.bdf")).is_err());
        assert!(read_nastran_file(&dir.join("missing.bdf")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_beam_library_section_of_constant_size_reads_like_a_bar_one_and_a_tapered_one_is_refused() {
        let section = |card: &str| {
            deck_with(
                "  SPC = 1\n  LOAD = 1\n",
                &format!("{card}\nFORCE,1,2,0,5000.0,0.0,-1.0,0.0\n"),
            )
            .replace("PBAR,1,1,5.0E-3,8.0E-6,8.0E-6,1.0E-5\n", "")
            .replace("CBAR,1,1,1,2,0.0,1.0,0.0", "CBEAM,1,1,1,2,0.0,1.0,0.0")
        };
        let bar = read_nastran(&section("PBARL,1,1,,TUBE\n,0.05,0.04")).expect("reads");
        let beam = read_nastran(&section("PBEAML,1,1,,TUBE\n,0.05,0.04,,YES,1.0,0.05,0.04"))
            .expect("reads");
        close(
            solve(&bar.model).expect("solves").max_displacement().1,
            solve(&beam.model).expect("solves").max_displacement().1,
            1e-12,
        );
        let e = read_nastran(&section("PBEAML,1,1,,TUBE\n,0.05,0.04,,YES,1.0,0.06,0.04"))
            .expect_err("tapered")
            .to_string();
        assert!(e.contains("tapered"), "{e}");
    }

    #[test]
    fn a_bar_without_a_property_identifier_takes_its_own_number() {
        let d = deck_with(
            "  SPC = 1\n  LOAD = 1\n",
            "FORCE,1,2,0,5000.0,0.0,-1.0,0.0\n",
        )
        .replace("CBAR,1,1,1,2,", "CBAR,1,,1,2,");
        // The element is number 1 and so is the property.
        assert!(read_nastran(&d).is_ok());
    }

    /// Reads every deck under `$VORTIA_REAL_DECKS` (real decks downloaded from the internet) and
    /// says what happened to each. Run with
    /// `VORTIA_REAL_DECKS=dir cargo test -p vortia-struct --lib real_decks -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a folder of downloaded decks"]
    fn real_decks_are_read_or_refused_never_crash() {
        let Ok(root) = std::env::var("VORTIA_REAL_DECKS") else {
            return;
        };
        let mut stack = vec![std::path::PathBuf::from(root)];
        let (mut read, mut refused) = (0, 0);
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let nastran = matches!(ext.as_str(), "bdf" | "dat" | "nas" | "blk");
                if !nastran && ext != "inp" {
                    continue;
                }
                let got = std::panic::catch_unwind(|| {
                    let format = if nastran {
                        Format::Nastran
                    } else {
                        Format::Abaqus
                    };
                    format.read_file_any(&path)
                });
                let name = path.display();
                match got {
                    Err(_) => panic!("{name}: the reader panicked"),
                    Ok(Ok(parsed)) => {
                        read += 1;
                        let (kind, nodes, members, verdict) = match &parsed {
                            Parsed::Plane(i) => (
                                "plane",
                                i.model.nodes.len(),
                                i.model.members.len(),
                                match solve(&i.model) {
                                    Ok(s) => {
                                        format!(
                                            "solved, largest displacement {:.6e} m",
                                            s.max_displacement().1
                                        )
                                    }
                                    Err(e) => format!("not solved: {e}"),
                                },
                            ),
                            Parsed::Space(i) => (
                                "space",
                                i.model.nodes.len(),
                                i.model.members.len(),
                                match crate::space::solve_space(&i.model) {
                                    Ok(s) => {
                                        format!(
                                            "solved, largest displacement {:.6e} m",
                                            s.max_displacement().1
                                        )
                                    }
                                    Err(e) => format!("not solved: {e}"),
                                },
                            ),
                        };
                        println!(
                            "READ    {name}: {kind}, {nodes} nodes, {members} members; {verdict}"
                        );
                    }
                    Ok(Err(e)) => {
                        refused += 1;
                        println!("REFUSED {name}: {e}");
                    }
                }
            }
        }
        println!("{read} read, {refused} refused");
    }
}
