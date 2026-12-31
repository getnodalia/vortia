// SPDX-License-Identifier: MIT OR Apache-2.0
//! The flow inside a part: a closed surface made of named pieces, each an inlet, an outlet, a
//! symmetry plane or a wall. Every inlet has its own speed, temperature and turbulence, so two
//! streams that mix are a case of this kind; [`Inside::elbow`] is the mixing elbow of Ansys
//! Fluent's first tutorial. Incompressible and steady, laminar or k-ω SST, and the heat does not
//! act on the flow.
//!
//! The mesh is the octree mesher's with thin layers on the walls. The first layer follows from the
//! `y⁺` asked for and the friction of a smooth pipe (Petukhov) at the opening where the wall layer
//! is thinnest.

use std::collections::HashMap;

use vortia_mesh::bodymesh::{self, InsidePatch, InsideSpec, InsideStats, LayerSpec, SideKind};
use vortia_mesh::cavity::cavities;
use vortia_mesh::elbow::MixingElbow;
use vortia_mesh::stl::Stl;
use vortia_mesh::vectors::{norm, sub};

use crate::duct::{Eddies, EddyModel, LAMINAR, RESOLVED, Relaxation, settings};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::{MAX_CELLS, size};

/// Cells across the widest opening when no cell size is given.
const ACROSS: f64 = 25.0;
/// The angle, in degrees, a surface in one part has to turn for a new piece to begin.
pub const EDGE: f64 = 30.0;
/// Each layer is this much thicker than the one under it.
const GROWTH: f64 = 1.2;
/// The `y⁺` asked for when none is given: on a wall the mesh reaches, and under wall functions.
const DEFAULT_RESOLVED: f64 = 1.0;
const WITH_WALL_FUNCTIONS: f64 = 40.0;

/// What a piece of the surface is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece {
    /// A wall nothing passes through, not even heat.
    Wall,
    /// A wall held at a temperature, in K.
    WarmWall(f64),
    /// A wall that gives this heat flux to the fluid, in W/m² (negative cools).
    HeatedWall(f64),
    /// A plane of symmetry.
    Symmetry,
    Inlet(Stream),
    /// Where the fluid leaves, at a pressure of zero.
    Outlet,
}

/// What comes in through an inlet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stream {
    /// The speed, square to the opening, in m/s.
    pub speed: f64,
    /// In K.
    pub temperature: f64,
    /// The turbulence intensity, a fraction of the speed.
    pub intensity: f64,
}

impl Default for Stream {
    fn default() -> Self {
        Self {
            speed: 1.0,
            temperature: 300.0,
            intensity: 0.05,
        }
    }
}

/// The flow inside a part.
#[derive(Debug, Clone, PartialEq)]
pub struct Inside {
    /// The part's inner surface, in metres: closed, its parts the pieces.
    pub surface: Stl,
    /// What each part of the surface is, in their order.
    pub pieces: Vec<Piece>,
    /// How many times the cells are halved at each part.
    pub levels: Vec<u8>,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    pub prandtl: f64,
    /// The fluid's density times its specific heat, in J/(m³ K).
    pub rho_cp: f64,
    /// The size of a cell away from the walls, in metres; 0 takes a 25th of the widest opening.
    pub cell: f64,
    /// The `y⁺` the first layer is sized for.
    pub y_plus: f64,
    /// The turbulence model, where the flow is turbulent.
    pub model: EddyModel,
    /// The most layers on the walls; 0 for none.
    pub layers: usize,
}

/// An opening of the part, measured on its surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Opening {
    pub name: String,
    /// In m².
    pub area: f64,
    /// Four times the area over the length of its rim on the walls, in metres.
    pub hydraulic_diameter: f64,
    /// The mean speed through it, in m/s.
    pub speed: f64,
    pub reynolds: f64,
    /// The way out of the part.
    pub normal: [f64; 3],
}

/// The passages of a solid part, from which one is taken.
#[derive(Debug, Clone, PartialEq)]
pub struct Passages {
    /// The volume of each, in m³, the most voluminous first, and how many openings it has.
    pub found: Vec<(f64, usize)>,
    /// How many holes come out through a face that is not flat. Their passages are left out.
    pub not_flat: usize,
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(CaseError::Invalid(message.into()))
}

impl Inside {
    /// Water inside `surface`. A surface in one part is split into its faces. The parts named like
    /// an inlet, an outlet or a symmetry plane are one, and the rest are walls.
    pub fn new(surface: Stl) -> Self {
        let surface = if surface.parts.len() < 2 || surface.part_of_each().is_none() {
            surface.split_at_edges(EDGE)
        } else {
            surface.facing_out()
        };
        let pieces = surface
            .parts
            .iter()
            .map(|p| {
                let name = p.name.to_lowercase();
                if name.contains("inlet") {
                    Piece::Inlet(Stream::default())
                } else if name.contains("outlet") {
                    Piece::Outlet
                } else if name.contains("symmetry") {
                    Piece::Symmetry
                } else {
                    Piece::Wall
                }
            })
            .collect();
        let levels = vec![0; surface.parts.len()];
        Self {
            surface,
            pieces,
            levels,
            viscosity: 1.0e-6,
            prandtl: 7.0,
            rho_cp: 4.18e6,
            cell: 0.0,
            y_plus: DEFAULT_RESOLVED,
            model: EddyModel::default(),
            layers: bodymesh::MAX_LAYERS,
        }
    }

    /// Water in the space inside a solid part, through its passage number `passage`: 1 is the most
    /// voluminous. Its openings are outlets until one is made an inlet, and its walls are cut into
    /// faces where they turn by more than `edge` degrees.
    pub fn of_solid(solid: &Stl, passage: usize, edge: f64) -> Result<(Self, Passages)> {
        let inside = cavities(solid, edge).map_err(|e| CaseError::Invalid(e.to_string()))?;
        let passages = Passages {
            found: inside
                .passages
                .iter()
                .map(|p| (p.volume, p.openings))
                .collect(),
            not_flat: inside.not_flat,
        };
        let count = passages.found.len();
        let Some(chosen) = passage
            .checked_sub(1)
            .and_then(|n| inside.passages.into_iter().nth(n))
        else {
            return invalid(if count > 0 {
                format!("there is no passage {passage} in the part: it has {count}")
            } else if passages.not_flat > 0 {
                "the passages of the part come out through a face that is not flat: end them on \
                 a flat face in the CAD program"
                    .to_owned()
            } else {
                "there is no space in the part that a fluid can go through: it needs two \
                 openings or more in flat faces"
                    .to_owned()
            });
        };
        let mut part = Self::new(chosen.surface);
        for piece in part.pieces.iter_mut().take(chosen.openings) {
            *piece = Piece::Outlet;
        }
        Ok((part, passages))
    }

    /// Water at 293.15 K and 0.4 m/s in the main pipe of an elbow, and at 313.15 K and 1.2 m/s in
    /// the thinner pipe that joins it: with the sizes of [`MixingElbow::default`], the case of
    /// Ansys Fluent's first tutorial.
    pub fn elbow(sizes: &MixingElbow) -> Result<Self> {
        let surface = sizes
            .surface()
            .map_err(|e| CaseError::Invalid(e.to_string()))?;
        let mut elbow = Self::new(surface);
        for (name, value) in [
            ("viscosity", 8.0e-7),
            // μ·cp/k = 8e-4 · 4216 / 0.677.
            ("prandtl", 4.982),
            ("rho-cp", 4.216e6),
            ("cold-inlet.speed", 0.4),
            ("cold-inlet.temperature", 293.15),
            ("hot-inlet.speed", 1.2),
            ("hot-inlet.temperature", 313.15),
            ("hot-inlet.levels", 1.0),
            ("wall-side.levels", 1.0),
        ] {
            elbow.set(name, value)?;
        }
        Ok(elbow)
    }

    fn part(&self, name: &str) -> Result<usize> {
        let found = self.surface.parts.iter().position(|p| p.name == name);
        found.map_or_else(
            || {
                let names: Vec<&str> = self.surface.parts.iter().map(|p| p.name.as_str()).collect();
                invalid(format!(
                    "the part has no piece '{name}': it has {}",
                    names.join(", ")
                ))
            },
            Ok,
        )
    }

    /// Says what a piece is: `inlet`, `outlet`, `symmetry` or `wall`.
    pub fn set_piece(&mut self, name: &str, what: &str) -> Result<()> {
        let part = self.part(name)?;
        let piece = match what {
            "inlet" => Piece::Inlet(Stream::default()),
            "outlet" => Piece::Outlet,
            "symmetry" => Piece::Symmetry,
            "wall" => Piece::Wall,
            _ => {
                return invalid(format!(
                    "'{what}' is not what a piece can be: inlet, outlet, symmetry or wall"
                ));
            }
        };
        if let Some(p) = self.pieces.get_mut(part) {
            *p = piece;
        }
        Ok(())
    }

    /// Sets one number by its name: `viscosity`, `prandtl`, `rho-cp`, `cell`, `y-plus`, `layers`,
    /// `realizable-k-epsilon` (1 takes that model, 0 k-ω SST), or one of a piece after its name and a point: `speed`, `temperature` and `intensity` of an
    /// inlet, `temperature` or `heat-flux` of a wall, `levels` of any.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        if let Some((piece, what)) = name.rsplit_once('.') {
            let part = self.part(piece)?;
            if what == "levels" {
                let levels = u8::try_from(crate::whole(name, value)?).unwrap_or(u8::MAX);
                if let Some(l) = self.levels.get_mut(part) {
                    *l = levels;
                }
                return Ok(());
            }
            let Some(p) = self.pieces.get_mut(part) else {
                return invalid(format!("the piece '{piece}' is missing"));
            };
            match (what, p) {
                ("speed", Piece::Inlet(s)) => s.speed = value,
                ("temperature", Piece::Inlet(s)) => s.temperature = value,
                ("intensity", Piece::Inlet(s)) => s.intensity = value,
                ("temperature", p @ (Piece::Wall | Piece::WarmWall(_) | Piece::HeatedWall(_))) => {
                    *p = Piece::WarmWall(value);
                }
                ("heat-flux", p @ (Piece::Wall | Piece::WarmWall(_) | Piece::HeatedWall(_))) => {
                    *p = Piece::HeatedWall(value);
                }
                _ => {
                    return invalid(format!(
                        "'{what}' is not a setting of the piece '{piece}': an inlet has speed, \
                         temperature and intensity, a wall temperature or heat-flux, and any piece \
                         levels"
                    ));
                }
            }
            return Ok(());
        }
        match name {
            "viscosity" => self.viscosity = value,
            "prandtl" => self.prandtl = value,
            "rho-cp" => self.rho_cp = value,
            "cell" => self.cell = value,
            "y-plus" => self.y_plus = value,
            "realizable-k-epsilon" => self.choose_model(if value == 0.0 {
                EddyModel::KOmegaSst
            } else {
                EddyModel::RealizableKEpsilon
            }),
            "layers" => self.layers = crate::whole(name, value)?,
            _ => return Err(crate::unknown(name, "the flow inside a part")),
        }
        Ok(())
    }

    /// Takes a turbulence model, and with it the `y⁺` it starts from unless another was asked for:
    /// the k-ε model needs wall functions.
    pub fn choose_model(&mut self, model: EddyModel) {
        self.model = model;
        match model {
            EddyModel::RealizableKEpsilon if self.y_plus <= RESOLVED => {
                self.y_plus = WITH_WALL_FUNCTIONS;
            }
            EddyModel::KOmegaSst if self.y_plus == WITH_WALL_FUNCTIONS => {
                self.y_plus = DEFAULT_RESOLVED;
            }
            _ => {}
        }
    }

    fn is_wall(&self, part: usize) -> bool {
        matches!(
            self.pieces.get(part),
            Some(Piece::Wall | Piece::WarmWall(_) | Piece::HeatedWall(_))
        )
    }

    /// The inlets and outlets with what goes through them. What comes in leaves through the
    /// outlets at one mean speed.
    pub fn openings(&self) -> Result<Vec<Opening>> {
        let Some(part_of) = self.surface.part_of_each() else {
            return invalid("the surface has no pieces to tell the inlets and outlets by");
        };
        let corner = |v: u32| {
            self.surface
                .vertices
                .get(v as usize)
                .copied()
                .unwrap_or_default()
        };
        // The parts on each side of an edge.
        let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        let mut areas = vec![([0.0; 3], 0.0); self.surface.parts.len()];
        for (tri, &part) in self.surface.triangles.iter().zip(&part_of) {
            let [a, b, c] = *tri;
            for (p, q) in [(a, b), (b, c), (c, a)] {
                edges.entry((p.min(q), p.max(q))).or_default().push(part);
            }
            let (u, v) = (sub(corner(b), corner(a)), sub(corner(c), corner(a)));
            let s = [
                0.5 * (u[1] * v[2] - u[2] * v[1]),
                0.5 * (u[2] * v[0] - u[0] * v[2]),
                0.5 * (u[0] * v[1] - u[1] * v[0]),
            ];
            if let Some((sum, total)) = areas.get_mut(part) {
                *sum = [sum[0] + s[0], sum[1] + s[1], sum[2] + s[2]];
                *total += norm(s);
            }
        }
        let mut rims = vec![0.0; self.surface.parts.len()];
        for ((p, q), parts) in &edges {
            if let [a, b] = parts.as_slice() {
                for (part, other) in [(*a, *b), (*b, *a)] {
                    if self.is_wall(other)
                        && let Some(r) = rims.get_mut(part)
                    {
                        *r += norm(sub(corner(*p), corner(*q)));
                    }
                }
            }
        }
        let (mut flow, mut out) = (0.0, 0.0);
        for (piece, (_, area)) in self.pieces.iter().zip(&areas) {
            match piece {
                Piece::Inlet(s) => flow += s.speed * area,
                Piece::Outlet => out += area,
                _ => {}
            }
        }
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let mut openings = Vec::new();
        for (((piece, part), &(sum, area)), &rim) in self
            .pieces
            .iter()
            .zip(&self.surface.parts)
            .zip(&areas)
            .zip(&rims)
        {
            let speed = match piece {
                Piece::Inlet(s) => size("the speed of an inlet", s.speed, 1.0e5)?,
                Piece::Outlet => flow / out,
                _ => continue,
            };
            let net = norm(sum);
            if net < 0.99 * area {
                return invalid(format!("the opening '{}' has to be flat", part.name));
            }
            if rim <= 0.0 {
                return invalid(format!("the opening '{}' has no wall round it", part.name));
            }
            let hydraulic_diameter = 4.0 * area / rim;
            openings.push(Opening {
                name: part.name.clone(),
                area,
                hydraulic_diameter,
                speed,
                reynolds: speed * hydraulic_diameter / nu,
                normal: sum.map(|x| x / net),
            });
        }
        let has = |f: fn(&Piece) -> bool| self.pieces.iter().any(f);
        if !has(|p| matches!(p, Piece::Inlet(_))) || !has(|p| matches!(p, Piece::Outlet)) {
            return invalid("the flow inside a part needs at least one inlet and one outlet");
        }
        Ok(openings)
    }

    /// Whether every opening is under the Reynolds number at which a pipe turns turbulent.
    pub fn is_laminar(&self) -> Result<bool> {
        Ok(self.openings()?.iter().all(|o| o.reynolds < LAMINAR))
    }

    /// Whether anything makes the temperature differ from one place to another.
    pub fn has_heat(&self) -> bool {
        let mut first = None;
        self.pieces.iter().any(|p| match p {
            Piece::HeatedWall(q) => *q != 0.0,
            Piece::Inlet(Stream { temperature: t, .. }) | Piece::WarmWall(t) => {
                *first.get_or_insert(*t) != *t
            }
            _ => false,
        })
    }

    /// The temperature the streams have once mixed, in K, when no wall takes or gives heat.
    pub fn mixed_temperature(&self) -> Result<Option<f64>> {
        let openings = self.openings()?;
        let adiabatic = !self
            .pieces
            .iter()
            .any(|p| matches!(p, Piece::WarmWall(_) | Piece::HeatedWall(_)));
        let (mut flow, mut heat) = (0.0, 0.0);
        for (piece, part) in self.pieces.iter().zip(&self.surface.parts) {
            if let Piece::Inlet(s) = piece
                && let Some(o) = openings.iter().find(|o| o.name == part.name)
            {
                flow += o.area * o.speed;
                heat += o.area * o.speed * s.temperature;
            }
        }
        Ok((adiabatic && flow > 0.0).then_some(heat / flow))
    }

    /// The size of a cell away from the walls.
    fn base(&self, openings: &[Opening]) -> Result<f64> {
        if self.cell == 0.0 {
            let widest = openings
                .iter()
                .map(|o| o.hydraulic_diameter)
                .fold(0.0, f64::max);
            return Ok(widest / ACROSS);
        }
        size("the cell size", self.cell, 1.0e4)
    }

    /// The layers on the walls: as many as fill half a wall cell from the first one's thickness.
    fn layer_spec(&self, openings: &[Opening], cell: f64) -> Result<Option<LayerSpec>> {
        if self.layers == 0 {
            return Ok(None);
        }
        if self.layers > bodymesh::MAX_LAYERS {
            return invalid(format!(
                "at most {} prism layers can be grown",
                bodymesh::MAX_LAYERS
            ));
        }
        let room = 0.5 * cell;
        let first = if openings.iter().all(|o| o.reynolds < LAMINAR) {
            0.1 * cell
        } else {
            let y_plus = size("y-plus", self.y_plus, 1.0e4)?;
            openings
                .iter()
                .filter(|o| o.reynolds >= LAMINAR)
                .map(|o| {
                    let friction = (0.790 * o.reynolds.ln() - 1.64).powi(-2);
                    // The centre of the first cell is at y+, so its far side is at twice that.
                    2.0 * y_plus * self.viscosity / (o.speed * (friction / 8.0).sqrt())
                })
                .fold(f64::INFINITY, f64::min)
        };
        let mut count = 0;
        let (mut total, mut next) = (0.0, first);
        while count < self.layers && total + next <= room {
            total += next;
            next *= GROWTH;
            count += 1;
        }
        Ok((count > 0).then_some(LayerSpec {
            count,
            first,
            ratio: GROWTH,
            reach: 0.5,
        }))
    }

    /// The mesher's specification for this part.
    pub fn spec(&self) -> Result<InsideSpec> {
        let openings = self.openings()?;
        let cell = self.base(&openings)?;
        let patches = self
            .surface
            .parts
            .iter()
            .zip(&self.pieces)
            .zip(&self.levels)
            .map(|((part, piece), &level)| InsidePatch {
                name: part.name.clone(),
                kind: match piece {
                    Piece::Wall | Piece::WarmWall(_) | Piece::HeatedWall(_) => SideKind::Wall,
                    Piece::Symmetry => SideKind::Symmetry,
                    Piece::Inlet(_) | Piece::Outlet => SideKind::Patch,
                },
                level,
            })
            .collect();
        Ok(InsideSpec {
            cell,
            patches,
            regions: Vec::new(),
            layers: self.layer_spec(&openings, cell)?,
            max_cells: MAX_CELLS as usize,
        })
    }

    /// What the mesher makes of this part, and what it did.
    fn mesh(&self) -> Result<(vortia_foamfile::RawPolyMesh, InsideStats)> {
        bodymesh::mesh_inside(&self.surface, &self.spec()?)
            .map_err(|e| CaseError::Mesh(e.to_string()))
    }

    /// The case's files, and what the mesher did.
    pub(crate) fn files(&self) -> Result<(FileSet, InsideStats)> {
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let prandtl = size("the Prandtl number", self.prandtl, 1.0e5)?;
        let rho_cp = size("rho-cp", self.rho_cp, 1.0e9)?;
        let openings = self.openings()?;
        let eddies = if self.is_laminar()? {
            Eddies::None
        } else if self.y_plus <= RESOLVED {
            Eddies::Resolved
        } else {
            Eddies::WallFunctions
        };
        if self.model == EddyModel::RealizableKEpsilon && eddies == Eddies::Resolved {
            return invalid(
                "the realizable k-epsilon model needs wall functions: ask for a y-plus of 30 or more",
            );
        }
        let (raw, meshed) = self.mesh()?;
        let mut files = self.fields(&openings, eddies)?;
        let relax = Relaxation {
            pressure: 0.3,
            velocity: 0.8,
            eddies: if eddies == Eddies::WallFunctions {
                0.6
            } else {
                0.8
            },
            steep_mesh: true,
        };
        // Where a side pipe meets a main one the flow may go on moving in a few cells.
        let watch = "    openingsControl { change 0.001; iterations 100; }\n";
        files.extend(settings(
            (eddies, self.model),
            (nu, prandtl, rho_cp),
            &relax,
            watch,
        ));
        let set = FileSet {
            files,
            block_mesh_dict: String::new(),
            raw_mesh: Some(raw),
            solid_mesh: None,
            application: "simpleFoam",
        };
        Ok((set, meshed))
    }

    fn fields(&self, openings: &[Opening], eddies: Eddies) -> Result<Vec<File>> {
        let fixed = |v: &str| format!("type            fixedValue;\nvalue           uniform {v};");
        let leaving = |v: &str| {
            format!(
                "type            inletOutlet;\ninletValue      uniform {v};\nvalue           uniform {v};"
            )
        };
        let zero = "type            zeroGradient;".to_string();
        let calculated = "type            calculated;\nvalue           uniform 0;".to_string();
        // What each inlet brings: its velocity, its temperature, k and ω.
        let mut streams: HashMap<&str, (String, f64, f64, f64)> = HashMap::new();
        let (mut flow, mut mean) = (0.0, [0.0; 3]);
        for (piece, part) in self.pieces.iter().zip(&self.surface.parts) {
            let Piece::Inlet(s) = piece else { continue };
            let Some(o) = openings.iter().find(|o| o.name == part.name) else {
                continue;
            };
            let t = size("the temperature of an inlet", s.temperature, 1.0e5)?;
            let intensity = size("the turbulence intensity", s.intensity, 1.0)?;
            // Eddies of 7 % of the hydraulic diameter, those of a developed pipe flow.
            let k = 1.5 * (intensity * s.speed).powi(2);
            let omega = k.sqrt() / (0.09_f64.powf(0.25) * 0.07 * o.hydraulic_diameter);
            // No "-0" in the file.
            let u = o.normal.map(|n| -n * s.speed + 0.0);
            let u = u.map(|x| if x.abs() < 1e-12 * s.speed { 0.0 } else { x });
            streams.insert(
                &part.name,
                (format!("({} {} {})", u[0], u[1], u[2]), t, k, omega),
            );
            let through = o.area * s.speed;
            flow += through;
            for (m, x) in mean.iter_mut().zip([t, k, omega]) {
                *m += through * x;
            }
        }
        let [t0, k0, omega0] = mean.map(|m| m / flow);
        // One field: `of` gives a piece's condition, and nothing for a symmetry plane.
        let field = |class: &str,
                     path: &'static str,
                     dims: &str,
                     internal: &str,
                     of: &dyn Fn(&Piece, &str) -> String| {
            let mut text = format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n",
                header(class, "", path.trim_start_matches("0/"))
            );
            for (piece, part) in self.pieces.iter().zip(&self.surface.parts) {
                let body = match piece {
                    Piece::Symmetry => "type            symmetryPlane;".to_string(),
                    _ => of(piece, &part.name),
                };
                text.push_str(&format!("    {}\n    {{\n", part.name));
                for line in body.lines() {
                    text.push_str(&format!("        {line}\n"));
                }
                text.push_str("    }\n");
            }
            text.push_str("}\n");
            File { path, text }
        };
        let come = |name: &str, pick: fn(&(String, f64, f64, f64)) -> String| {
            fixed(&streams.get(name).map(pick).unwrap_or_default())
        };
        let mut files = vec![
            field(
                "volVectorField",
                "0/U",
                "[0 1 -1 0 0 0 0]",
                "(0 0 0)",
                &|p, name| match p {
                    Piece::Inlet(_) => come(name, |s| s.0.clone()),
                    Piece::Outlet => zero.clone(),
                    _ => "type            noSlip;".into(),
                },
            ),
            field(
                "volScalarField",
                "0/p",
                "[0 2 -2 0 0 0 0]",
                "0",
                &|p, _| match p {
                    Piece::Outlet => fixed("0"),
                    _ => zero.clone(),
                },
            ),
        ];
        for piece in &self.pieces {
            match piece {
                Piece::WarmWall(t) => {
                    size("the temperature of a wall", *t, 1.0e5)?;
                }
                Piece::HeatedWall(q) if !q.is_finite() => {
                    return invalid("the heat flux must be a number");
                }
                _ => {}
            }
        }
        if self.has_heat() {
            files.push(field(
                "volScalarField",
                "0/T",
                "[0 0 0 1 0 0 0]",
                &t0.to_string(),
                &|p, name| match p {
                    Piece::Inlet(_) => come(name, |s| s.1.to_string()),
                    Piece::Outlet => leaving(&t0.to_string()),
                    Piece::WarmWall(t) => fixed(&t.to_string()),
                    Piece::HeatedWall(q) => format!(
                        "type            turbulentHeatFluxTemperature;\nheatSource      flux;\nq               uniform {q};\nalphaEff        alphaEff;\nvalue           uniform {t0};"
                    ),
                    _ => zero.clone(),
                },
            ));
        }
        if eddies == Eddies::None {
            return Ok(files);
        }
        files.push(field(
            "volScalarField",
            "0/k",
            "[0 2 -2 0 0 0 0]",
            &k0.to_string(),
            &|p, name| match p {
                Piece::Inlet(_) => come(name, |s| s.2.to_string()),
                Piece::Outlet => leaving(&k0.to_string()),
                // A mesh that reaches the wall sees the eddies die there.
                _ if eddies == Eddies::Resolved => fixed("1e-12"),
                _ => format!("type            kqRWallFunction;\nvalue           uniform {k0};"),
            },
        ));
        files.push(match self.model {
            EddyModel::KOmegaSst => field(
                "volScalarField",
                "0/omega",
                "[0 0 -1 0 0 0 0]",
                &omega0.to_string(),
                &|p, name| match p {
                    Piece::Inlet(_) => come(name, |s| s.3.to_string()),
                    Piece::Outlet => leaving(&omega0.to_string()),
                    _ => format!(
                        "type            omegaWallFunction;\nvalue           uniform {omega0};"
                    ),
                },
            ),
            EddyModel::RealizableKEpsilon => {
                // ε = Cμ k ω: the same eddies, said the other way.
                let epsilon0 = 0.09 * k0 * omega0;
                field(
                    "volScalarField",
                    "0/epsilon",
                    "[0 2 -3 0 0 0 0]",
                    &epsilon0.to_string(),
                    &|p, name| match p {
                        Piece::Inlet(_) => come(name, |s| (0.09 * s.2 * s.3).to_string()),
                        Piece::Outlet => leaving(&epsilon0.to_string()),
                        _ => format!(
                            "type            epsilonWallFunction;\nvalue           uniform {epsilon0};"
                        ),
                    },
                )
            }
        });
        files.push(field(
            "volScalarField",
            "0/nut",
            "[0 2 -1 0 0 0 0]",
            &(k0 / omega0).to_string(),
            &|p, _| match p {
                Piece::Inlet(_) | Piece::Outlet => calculated.clone(),
                _ => "type            nutkWallFunction;\nvalue           uniform 0;".into(),
            },
        ));
        Ok(files)
    }
}
