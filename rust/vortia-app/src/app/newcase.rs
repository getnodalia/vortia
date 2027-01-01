//! Home's "New": the form that starts a case (`vortia_cases`).

use crate::i18n::{tr, trf};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Context, DragValue, Frame, Margin, RichText, Ui};
use nodalia_theme::engineering::home as page;
use nodalia_theme::engineering::{self as eng, Look, layout};
use nodalia_theme::{Palette, for_egui, space};
use vortia_cases::{
    Airfoil, Cavity, Channel, Drawn, Duct, DuctSection, DuctWall, EddyModel, Enclosure,
    EnclosureShape, Geometry, Impeller, InTime, Jet, Nozzle, NozzleKind, Plate, StirredTank,
    TransonicAirfoil, TubeArrangement, TubeBank, TubeWall,
};
use vortia_sketch::Measure;

mod airfoils;
mod dimensions;
mod studio;

use airfoils::{ProfileForm, airfoil_fields, transonic_fields};

use super::case_art::{self, Art};
use super::imported::{Imported, Recipe};
use super::inside::InsideForm;
use super::modelled::Modelled;
use super::module_start::link;
use super::results::{Slot, spawn};
use crate::region_editor::{self, Canvas, RegionEditor, Role, Tool};
use crate::sketch_editor::{SketchEditor, Template};

/// Which of the cases Home offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Channel,
    Duct,
    TubeBank,
    StirredTank,
    Impeller,
    Elbow,
    Cavity,
    Enclosure,
    Plate,
    Airfoil,
    TransonicAirfoil,
    PlanarNozzle,
    AxisymmetricNozzle,
    Jet,
    Sketch,
    Region,
    Imported,
    Inside,
    Modelled,
}

impl Kind {
    #[cfg(test)]
    const ALL: [Kind; 19] = [
        Kind::Channel,
        Kind::Duct,
        Kind::TubeBank,
        Kind::StirredTank,
        Kind::Impeller,
        Kind::Elbow,
        Kind::Cavity,
        Kind::Enclosure,
        Kind::Plate,
        Kind::Airfoil,
        Kind::TransonicAirfoil,
        Kind::PlanarNozzle,
        Kind::AxisymmetricNozzle,
        Kind::Jet,
        Kind::Sketch,
        Kind::Region,
        Kind::Imported,
        Kind::Inside,
        Kind::Modelled,
    ];

    fn title(self) -> &'static str {
        match self {
            Kind::Channel => tr("Channel"),
            Kind::Duct => tr("Heated duct"),
            Kind::TubeBank => tr("Tube bank"),
            Kind::StirredTank => tr("Stirred tank"),
            Kind::Impeller => tr("Fan or pump"),
            Kind::Elbow => tr("Mixing elbow"),
            Kind::Cavity => tr("Cavity"),
            Kind::Enclosure => tr("Heated enclosure"),
            Kind::Plate => tr("Flat plate"),
            Kind::Airfoil => tr("Airfoil"),
            Kind::TransonicAirfoil => tr("Compressible airfoil"),
            Kind::PlanarNozzle => tr("Planar nozzle"),
            Kind::AxisymmetricNozzle => tr("Axisymmetric nozzle"),
            Kind::Jet => tr("Jet into the atmosphere"),
            Kind::Sketch => tr("From sketch"),
            Kind::Region => tr("Drawn region"),
            Kind::Imported => tr("Around a CAD file"),
            Kind::Inside => tr("Inside a CAD file"),
            Kind::Modelled => tr("Model a part"),
        }
    }

    /// The line under the name on its card.
    fn tagline(self) -> &'static str {
        match self {
            Kind::Channel => tr("Laminar flow in a duct"),
            Kind::Duct => tr("Heat transfer in a pipe"),
            Kind::TubeBank => tr("Flow across heated tubes"),
            Kind::StirredTank => tr("Blades that turn in a tank"),
            Kind::Impeller => tr("A centrifugal wheel, with or without casing"),
            Kind::Elbow => tr("Two streams that mix in a pipe"),
            Kind::Cavity => tr("Lid-driven square box"),
            Kind::Enclosure => tr("Air moved by a hot wall"),
            Kind::Plate => tr("Boundary layer on a plate"),
            Kind::Airfoil => tr("NACA 4-digit, any angle"),
            Kind::TransonicAirfoil => tr("Near the speed of sound, with shocks"),
            Kind::PlanarNozzle => tr("Compressible slot nozzle"),
            Kind::AxisymmetricNozzle => tr("Compressible, as a wedge"),
            Kind::Jet => tr("Orifice into the open air"),
            Kind::Sketch => tr("A duct wall you dimension"),
            Kind::Region => tr("Outline with named edges"),
            Kind::Imported => tr("STL, OBJ, STEP, DXF…"),
            Kind::Inside => tr("Pipes, valves, manifolds…"),
            Kind::Modelled => tr("With Nodalia's own kernel"),
        }
    }

    /// Whether the case is drawn in the studio, with the ribbon, the Browser and the canvas of a
    /// CAD, rather than filled in on a page.
    pub(super) fn studio(self) -> bool {
        matches!(self, Kind::Sketch | Kind::Region | Kind::Modelled)
    }

    /// The groups the gallery lists, with what each holds: a geometry of your own first.
    const GROUPS: [(&'static str, &'static [Kind]); 2] = [
        (
            "Your own geometry",
            &[
                Kind::Region,
                Kind::Sketch,
                Kind::Modelled,
                Kind::Imported,
                Kind::Inside,
            ],
        ),
        (
            "Ready-made cases",
            &[
                Kind::Channel,
                Kind::Duct,
                Kind::TubeBank,
                Kind::StirredTank,
                Kind::Impeller,
                Kind::Elbow,
                Kind::Cavity,
                Kind::Enclosure,
                Kind::Plate,
                Kind::Airfoil,
                Kind::TransonicAirfoil,
                Kind::PlanarNozzle,
                Kind::AxisymmetricNozzle,
                Kind::Jet,
            ],
        ),
    ];

    fn about(self) -> &'static str {
        match self {
            Kind::Channel => {
                "A straight 2D channel with the fluid coming in on the left: laminar, incompressible, steady (simpleFoam)."
            }
            Kind::Duct => {
                "A round pipe, or the space between two wide plates, whose wall heats or cools what flows through it. Incompressible and steady (simpleFoam): laminar below a Reynolds number of 2300, k-ω SST above it. The heat does not change the flow. The results give the Nusselt number and the friction beside those of a smooth pipe."
            }
            Kind::TubeBank => {
                "One period of the tubes of a heat exchanger, deep in the bank, where every row sees the same flow. Incompressible and steady (simpleFoam), or followed in time (pimpleFoam): laminar below a Reynolds number of 300, k-ω SST above it. The heat does not change the flow. The results give the Nusselt number and the pressure drop of a row beside the correlations."
            }
            Kind::StirredTank => {
                "A tank with a rotor in the middle, seen from above, with or without baffles on its wall. Incompressible and steady (simpleFoam), with the fluid around the blades solved in a frame that turns with them: laminar below a Reynolds number of 300, turbulent above it. The results give the torque and the power for each metre of blade. Without blades or baffles it is the flow between two cylinders, whose laminar torque is known exactly. The whole tank can also be solved in 3D, with a Rushton turbine or with pitched blades."
            }
            Kind::Impeller => {
                "The wheel of a centrifugal fan or pump: curved blades between two discs, alone or in a spiral casing. Incompressible, turbulent and steady (simpleFoam), with the fluid around the blades solved in a frame that turns with them, in a section of one cell between the discs or in 3D. The results give the torque, the power, the head and the efficiency. By default, the pump wheel Pedersen, Larsen and Jacobsen measured in 2003."
            }
            Kind::Elbow => {
                "A pipe that turns a right angle, with a thinner one that joins it in the bend and brings a warmer stream: the first tutorial of Ansys Fluent. Half of it is meshed in 3D, with layers on the walls. Incompressible and steady (simpleFoam): laminar below a Reynolds number of 2300, k-ω SST above it. The heat does not change the flow. The results give the flow, the pressure and the temperature at each inlet and outlet."
            }
            Kind::Inside => {
                "What flows inside a part read from a file: the closed surface of the space the fluid fills, or the solid part around it, as an STL, OBJ, PLY, glTF or STEP. Say which of its pieces are inlets and outlets; a file in one piece is cut into its faces. Meshed in 3D by octree refinement with layers on the walls. Incompressible and steady (simpleFoam): laminar below a Reynolds number of 2300, k-ω SST above it. The heat does not change the flow."
            }
            Kind::Cavity => {
                "A square box closed on every side whose top wall slides: laminar, incompressible, steady (simpleFoam). Reynolds number 100 by default, the case of Ghia et al. (1982)."
            }
            Kind::Enclosure => {
                "A closed box of air with a hot wall and a cold one: the fluid moves because the warm side weighs less. Laminar and steady (buoyantBoussinesqSimpleFoam), for temperature differences of up to about 30 K in air and Rayleigh numbers of up to about 10⁸. The case of de Vahl Davis (1983)."
            }
            Kind::Plate => {
                "A flat plate in a uniform stream with a slip wall ahead of it: laminar, incompressible, steady (simpleFoam). Reynolds number 10⁵ on the plate by default, the boundary layer Blasius solved."
            }
            Kind::Airfoil => {
                "A NACA 4-digit airfoil in a stream at any angle of attack, on a C-grid Vortia meshes itself: turbulent, incompressible, steady (simpleFoam) with Spalart–Allmaras or k-ω SST. Lift, drag and moment coefficients and the Cp curve come out of `vortia airfoil`. The NACA 0012 at Reynolds 6·10⁶ by default."
            }
            Kind::TransonicAirfoil => {
                "An airfoil in air near the speed of sound, where shocks stand on it: compressible, steady (vortiaCentralFoam), without viscosity or turbulent with k-ω SST or Spalart–Allmaras, on a C-grid Vortia meshes itself. Its lift, drag and pressure along the chord are in the results. The RAE 2822 at Mach 0.73 by default, a wind-tunnel test Fluent is also checked against."
            }
            Kind::PlanarNozzle => {
                "A converging-diverging slot between two walls: compressible air, k-ω SST, steady (rhoSimpleFoam)."
            }
            Kind::AxisymmetricNozzle => {
                "A converging-diverging nozzle as a 5° wedge of its body of revolution: compressible air, k-ω SST, steady (rhoSimpleFoam)."
            }
            Kind::Jet => {
                "A small orifice in a wall that lets air out into the open atmosphere, as a 5° wedge of the body of revolution: compressible, k-ω SST, steady (rhoSimpleFoam). The practice case of a jet at a pressure ratio of 1.18."
            }
            Kind::Sketch => {
                "A duct whose wall you dimension in a sketch: lines and arcs held by lengths, heights and radii, meshed by Vortia itself and run as a nozzle (rhoSimpleFoam). The sketch is kept in the case."
            }
            Kind::Imported => {
                "A body read from a file in a wind tunnel built around it: an STL, OBJ, PLY, glTF or STEP surface is meshed in 3D by octree refinement (Spalart–Allmaras or k-ω SST), a DXF drawing, say the side of a car or a wing section, in 2D with triangles (laminar, incompressible). The drag is the force on the patch `body`."
            }
            Kind::Modelled => {
                "A part you model here with Nodalia's own kernel, like the ones of Torno and Forja: boxes, cylinders, cones, spheres, tori, a wing section or a DXF outline pushed along an axis, an outline turned about it, each added to the part, cut out of it or intersected with it. The flow around it is meshed in 3D by octree refinement (Spalart–Allmaras or k-ω SST); the part can also be saved as an STL. The drag is the force on the patch `body`."
            }
            Kind::Region => {
                "A closed outline you dimension in a sketch, with a name on every edge: `inlet` is where the fluid comes in, `outlet` where it leaves, `symmetry` a symmetry plane and any other name a wall. Meshed with triangles by Vortia itself and run as laminar, incompressible, steady flow (simpleFoam). The sketch is kept in the case."
            }
        }
    }
}

/// What the form holds.
pub(super) struct NewCase {
    kind: Kind,
    /// The folder the case is written to.
    folder: String,
    channel: Channel,
    duct: Duct,
    tube_bank: TubeBank,
    stirred_tank: StirredTank,
    impeller: Impeller,
    cavity: Cavity,
    enclosure: Enclosure,
    plate: Plate,
    airfoil: Airfoil,
    transonic: TransonicAirfoil,
    /// Where the profiles of both airfoils come from.
    airfoil_profile: ProfileForm,
    transonic_profile: ProfileForm,
    planar: Nozzle,
    wedge: Nozzle,
    jet: Jet,
    /// The template the duct wall starts from.
    template: Template,
    /// The drawing that is not on show: the duct wall while a region is drawn, and the other way.
    parked: RegionEditor,
    on_wall: bool,
    /// The flow and mesh settings of the sketched duct; its walls come from the sketch.
    sketched: Nozzle,
    sketch_axisymmetric: bool,
    segments: usize,
    region: RegionEditor,
    /// The physics the drawn region was asked to be studied in instead.
    send: Option<&'static str>,
    cad: Option<Cad>,
    /// Set when the studio is left: whether the drawing is kept.
    left: Option<bool>,
    /// The saved sketch being typed for "Open sketch".
    region_file: String,
    /// The flow and mesh settings of the drawn region; its edges come from the sketch.
    drawn: Drawn,
    /// The body or drawing read from a file.
    imported: Imported,
    /// The mixing elbow, and the part read from a file to study what flows inside.
    elbow: InsideForm,
    inside: InsideForm,
    /// The part modelled here.
    modelled: Modelled,
    /// The case being written, on its thread.
    making: Slot<PathBuf>,
    /// Whether a kind was picked: until then the form is the gallery of kinds.
    chosen: bool,
    /// Where the pointer is over the studio's canvas, in millimetres, as of the last frame.
    cursor: Option<(f64, f64)>,
    /// Whether the studio's Browser, or its Properties, is put away to leave the canvas the room.
    browser_shut: bool,
    properties_shut: bool,
}

/// What the studio is open for, when it is not for a new fluids case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cad {
    /// A drawing of its own: where it is studied is chosen once it is drawn.
    Free,
    /// The outline of the study open in this module.
    Study(&'static str),
}

/// What the form asks for.
pub(super) enum Ask {
    Nothing,
    Create,
}

impl NewCase {
    /// Where the drawn region was asked to go, with the drawing.
    pub(super) fn send_sketch(&mut self) -> Option<(&'static str, vortia_sketch::Sketch)> {
        let to = self.send.take()?;
        Some((to, self.region.sketch().clone()))
    }

    /// The studio on `editor`, for a drawing or a study rather than a new case.
    pub(super) fn draw(&mut self, cad: Cad, editor: RegionEditor) {
        self.choose(Kind::Region);
        self.region = editor;
        self.cad = Some(cad);
    }

    /// Once the studio of a drawing or a study is left: what it was for, its editor, and whether
    /// the drawing is kept.
    pub(super) fn leaving(&self) -> Option<(Cad, &RegionEditor, bool)> {
        Some((self.cad?, &self.region, self.left?))
    }

    /// Leaves the CAD editor as its Done (`keep`) and Discard buttons do.
    #[cfg(test)]
    pub(super) fn leave_cad(&mut self, keep: bool) {
        self.left = Some(keep);
    }

    /// A change to the drawing that keeps it closed: the first edge cut in two.
    #[cfg(test)]
    pub(super) fn break_first_edge(&mut self) {
        let sketch = self.region.sketch().clone();
        let mut broken = sketch.clone();
        let ends = sketch
            .entities
            .first()
            .and_then(vortia_sketch::Entity::ends);
        let middle = ends.and_then(|(a, b)| {
            let (a, b) = (sketch.points.get(a)?, sketch.points.get(b)?);
            Some(((a.x + b.x) / 2.0, (a.y + b.y) / 2.0))
        });
        if let Some((x, y)) = middle
            && broken.break_at(0, x, y).is_ok()
        {
            self.region = RegionEditor::solid(broken);
        }
    }

    /// Opens on a drawn region made of `sketch`.
    pub(super) fn study_sketch(&mut self, sketch: &vortia_sketch::Sketch) {
        self.choose(Kind::Region);
        self.region = RegionEditor::solid(sketch.clone());
        self.region.solid = false;
    }

    /// A form that proposes `base/channel`, or the first name after it that is free.
    pub(super) fn new(base: &Path) -> Self {
        let mut form = Self {
            kind: Kind::Channel,
            folder: String::new(),
            channel: Channel::default(),
            duct: Duct::new(DuctSection::Pipe),
            tube_bank: TubeBank::new(TubeArrangement::Staggered),
            stirred_tank: StirredTank::default(),
            impeller: Impeller::default(),
            cavity: Cavity::default(),
            enclosure: Enclosure::default(),
            plate: Plate::default(),
            airfoil: Airfoil::default(),
            transonic: TransonicAirfoil::default(),
            airfoil_profile: ProfileForm::default(),
            transonic_profile: ProfileForm::transonic(),
            planar: Nozzle::new(NozzleKind::Planar),
            wedge: Nozzle::new(NozzleKind::Axisymmetric),
            jet: Jet::default(),
            template: Template::RoundedNozzle,
            parked: wall_editor(Template::RoundedNozzle),
            on_wall: false,
            sketched: Nozzle::new(NozzleKind::Axisymmetric),
            sketch_axisymmetric: true,
            segments: 60,
            region: RegionEditor::default(),
            send: None,
            cad: None,
            left: None,
            region_file: String::new(),
            drawn: Drawn::default(),
            imported: Imported::default(),
            elbow: InsideForm::elbow(),
            inside: InsideForm::file(),
            modelled: Modelled::default(),
            making: Slot::Idle,
            chosen: false,
            cursor: None,
            browser_shut: false,
            properties_shut: false,
        };
        form.propose(base);
        form
    }

    /// Where new cases go: the person's `Vortia` folder.
    pub(super) fn default_base() -> PathBuf {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map_or_else(|| PathBuf::from("."), PathBuf::from)
            .join("Vortia")
    }

    fn propose(&mut self, base: &Path) {
        let stem = match self.kind {
            Kind::Channel => "channel",
            Kind::Duct => "heated-duct",
            Kind::TubeBank => "tube-bank",
            Kind::StirredTank => "stirred-tank",
            Kind::Impeller => "impeller",
            Kind::Elbow => "mixing-elbow",
            Kind::Cavity => "cavity",
            Kind::Enclosure => "enclosure",
            Kind::Plate => "plate",
            Kind::Airfoil => "airfoil",
            Kind::TransonicAirfoil => "compressible-airfoil",
            Kind::PlanarNozzle => "planar-nozzle",
            Kind::AxisymmetricNozzle => "nozzle",
            Kind::Jet => "jet",
            Kind::Sketch => "sketch",
            Kind::Region => "region",
            Kind::Imported | Kind::Modelled => "body",
            Kind::Inside => "part",
        };
        let free = (1..1000)
            .map(|n| {
                if n == 1 {
                    stem.to_owned()
                } else {
                    format!("{stem}-{n}")
                }
            })
            .map(|name| base.join(name))
            .find(|path| !path.exists())
            .unwrap_or_else(|| base.join(stem));
        self.folder = free.display().to_string();
    }

    pub(super) fn choose_sketch(&mut self) {
        self.choose(Kind::Sketch);
    }

    /// Starts the case of `kind`: the form leaves the gallery for it.
    pub(super) fn choose(&mut self, kind: Kind) {
        let base = Path::new(self.folder.trim())
            .parent()
            .map_or_else(Self::default_base, Path::to_path_buf);
        self.kind = kind;
        self.chosen = true;
        self.show_drawing(kind == Kind::Sketch);
        self.propose(&base);
    }

    /// Puts the duct wall or the region in the editor.
    fn show_drawing(&mut self, wall: bool) {
        if wall != self.on_wall {
            std::mem::swap(&mut self.region, &mut self.parked);
            self.on_wall = wall;
        }
    }

    /// Starts the kind a command line names (`channel`, `region`, `model`…); false if it names
    /// none, which leaves the gallery.
    pub(super) fn choose_named(&mut self, key: &str) -> bool {
        let kind = match key {
            "channel" => Kind::Channel,
            "duct" => Kind::Duct,
            "tube-bank" => Kind::TubeBank,
            "stirred-tank" => Kind::StirredTank,
            "impeller" => Kind::Impeller,
            "elbow" => Kind::Elbow,
            "cavity" => Kind::Cavity,
            "enclosure" => Kind::Enclosure,
            "plate" => Kind::Plate,
            "airfoil" => Kind::Airfoil,
            "airfoil-compressible" => Kind::TransonicAirfoil,
            "planar" => Kind::PlanarNozzle,
            "nozzle" => Kind::AxisymmetricNozzle,
            "jet" => Kind::Jet,
            "sketch" => Kind::Sketch,
            "region" => Kind::Region,
            "body" => Kind::Imported,
            "inside" => Kind::Inside,
            "model" => Kind::Modelled,
            _ => return false,
        };
        self.choose(kind);
        true
    }

    /// Back to the gallery of kinds.
    fn leave(&mut self) {
        self.chosen = false;
    }

    /// Whether the gallery is showing, rather than the form of a kind.
    pub(super) fn in_gallery(&self) -> bool {
        !self.chosen
    }

    /// Whether the case is being drawn in the studio, which takes the whole window.
    pub(super) fn in_studio(&self) -> bool {
        self.chosen && self.kind.studio()
    }

    /// How to work out what the form describes, or why it cannot be made yet.
    fn recipe(&self) -> Result<Recipe, String> {
        let geometry = match self.kind {
            Kind::Channel => Geometry::Channel(self.channel.clone()),
            Kind::Duct => Geometry::Duct(self.duct.clone()),
            Kind::TubeBank => Geometry::TubeBank(self.tube_bank.clone()),
            Kind::StirredTank => Geometry::StirredTank(self.stirred_tank.clone()),
            Kind::Impeller => Geometry::Impeller(self.impeller.clone()),
            Kind::Cavity => Geometry::Cavity(self.cavity.clone()),
            Kind::Enclosure => Geometry::Enclosure(self.enclosure.clone()),
            Kind::Plate => Geometry::Plate(self.plate.clone()),
            Kind::Airfoil => match self.airfoil_profile.missing(&self.airfoil) {
                Some(why) => return Err(why),
                None => Geometry::Airfoil(self.airfoil.clone()),
            },
            Kind::TransonicAirfoil => match self.transonic_profile.missing(&self.transonic.foil) {
                Some(why) => return Err(why),
                None => Geometry::TransonicAirfoil(self.transonic.clone()),
            },
            Kind::PlanarNozzle => Geometry::Nozzle(self.planar.clone()),
            Kind::AxisymmetricNozzle => Geometry::Nozzle(self.wedge.clone()),
            Kind::Jet => Geometry::Jet(self.jet.clone()),
            Kind::Sketch => Geometry::Nozzle(self.sketched_nozzle()?),
            Kind::Region => Geometry::Drawn(self.drawn_region()?),
            Kind::Imported => return self.imported.recipe(),
            Kind::Elbow => return self.elbow.recipe(),
            Kind::Inside => return self.inside.recipe(),
            Kind::Modelled => self.modelled.geometry()?,
        };
        Ok(Box::new(move || Ok(geometry)))
    }

    /// The nozzle the sketch makes, with the flow and mesh settings of the form.
    fn sketched_nozzle(&self) -> Result<Nozzle, String> {
        let kind = if self.sketch_axisymmetric {
            NozzleKind::Axisymmetric
        } else {
            NozzleKind::Planar
        };
        let mut nozzle = Nozzle::from_sketch(kind, self.region.sketch(), self.segments)
            .map_err(|e| e.to_string())?;
        nozzle.inlet_speed = self.sketched.inlet_speed;
        nozzle.inlet_temperature = self.sketched.inlet_temperature;
        nozzle.outlet_pressure = self.sketched.outlet_pressure;
        nozzle.radial_cells = self.sketched.radial_cells;
        nozzle.cell_size = self.sketched.cell_size;
        Ok(nozzle)
    }

    /// The region the sketch makes, with the flow and mesh settings of the form.
    fn drawn_region(&self) -> Result<Drawn, String> {
        if let Some(missing) = self.region.missing() {
            return Err(missing.into());
        }
        let mut drawn = self.drawn.clone();
        drawn.sketch = self.region.sketch().clone();
        Ok(drawn)
    }

    /// Starts writing the case: meshing around a scan takes seconds, and the window goes on.
    pub(super) fn create(&mut self, ctx: &Context) -> Result<(), String> {
        if !self.making.is_working() {
            self.making = spawn(ctx, self.maker()?);
        }
        Ok(())
    }

    /// The folder of the case once it is written, or why it was not; once.
    pub(super) fn made(&mut self) -> Option<Result<PathBuf, String>> {
        self.making.take()
    }

    /// Writes the case before going on.
    #[cfg(test)]
    fn create_now(&self) -> Result<PathBuf, String> {
        self.maker()?()
    }

    /// The button that makes the case, or that it is being made; true when it is clicked.
    fn create_button(&self, ui: &mut Ui, p: &Palette) -> bool {
        if self.making.is_working() {
            ui.spinner();
            ui.label(tr("Making the case…"));
            return false;
        }
        // Nothing to make while the file is read or its surface repaired.
        let ready = match self.kind {
            Kind::Imported => !self.imported.is_busy(),
            Kind::Inside => !self.inside.is_busy(),
            _ => true,
        };
        ui.add_enabled_ui(ready, |ui| {
            super::accent_button(ui, p, tr("Create case")).clicked()
        })
        .inner
    }

    /// Writes the case the form describes now, on any thread; the folder it made, or why not.
    fn maker(&self) -> Result<impl FnOnce() -> Result<PathBuf, String> + Send + 'static, String> {
        let dir = PathBuf::from(self.folder.trim());
        if self.folder.trim().is_empty() {
            return Err(tr("Say which folder the case goes in.").into());
        }
        let recipe = self.recipe()?;
        // The drawing stays with the case it was meshed into.
        let sketch =
            matches!(self.kind, Kind::Sketch | Kind::Region).then(|| self.region.sketch().clone());
        Ok(move || {
            vortia_cases::create(&dir, &recipe()?).map_err(|e| e.to_string())?;
            if let Some(sketch) = sketch {
                RegionEditor::save_sketch(&sketch, &dir.join("sketch.vortia-sketch"))
                    .map_err(|e| e.to_string())?;
            }
            Ok(dir)
        })
    }

    /// Every kind of case on a card, the ones with a geometry of your own first.
    pub(super) fn gallery(&mut self, ui: &mut Ui, look: &Look) {
        let mut picked = None;
        for (heading, kinds) in Kind::GROUPS {
            let arts: Vec<_> = kinds
                .iter()
                .map(|kind| {
                    let art = Art::Case(*kind);
                    move |painter: &egui::Painter, at: egui::Rect| {
                        case_art::paint(painter, at, look, art);
                    }
                })
                .collect();
            let list: Vec<page::Start> = arts
                .iter()
                .zip(kinds)
                .map(|(art, kind)| page::Start {
                    art,
                    name: kind.title(),
                    detail: kind.tagline(),
                })
                .collect();
            let card = page::section(
                ui,
                look,
                tr(heading),
                |_| {},
                |ui| page::starts(ui, look, &list, |_, _| {}),
            );
            picked = card.and_then(|i| kinds.get(i)).copied().or(picked);
        }
        if let Some(kind) = picked {
            self.choose(kind);
        }
    }

    /// The form of the kind picked: its numbers beside what the case is, and where it goes.
    pub(super) fn detail(&mut self, ui: &mut Ui, look: &Look, notice: Option<&str>) -> Ask {
        let mut ask = Ask::Nothing;
        if link(ui, look, &format!("‹  {}", tr("All cases"))) {
            self.leave();
        }
        ui.add_space(6.0);
        page::greeting(ui, look, self.kind.title(), self.kind.tagline());
        super::home::notice(ui, look, notice);
        let total = ui.available_width();
        let gap = layout::GAP;
        let side = (total * 0.34).clamp(240.0, 360.0);
        let main = (total - side - gap).max(240.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                egui::vec2(main, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    card(ui, look, tr("Settings"), |ui| {
                        self.fields(ui, &look.palette)
                    })
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(side, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = gap;
                    card(ui, look, tr("About this case"), |ui| {
                        self.about_card(ui, look);
                    });
                    card(ui, look, tr("Where it is saved"), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.folder)
                                .frame(crate::app::field(ui))
                                .hint_text(tr("Folder for the new case"))
                                .desired_width(ui.available_width() - 16.0),
                        );
                        ui.add_space(space::SM);
                        ui.horizontal(|ui| {
                            if self.create_button(ui, &look.palette) {
                                ask = Ask::Create;
                            }
                        });
                    });
                },
            );
        });
        ask
    }

    /// The numbers of the kind picked.
    fn fields(&mut self, ui: &mut Ui, p: &Palette) {
        match self.kind {
            Kind::Channel => channel_fields(ui, &mut self.channel),
            Kind::Duct => duct_fields(ui, &mut self.duct),
            Kind::TubeBank => tube_bank_fields(ui, &mut self.tube_bank),
            Kind::StirredTank => stirred_tank_fields(ui, &mut self.stirred_tank),
            Kind::Impeller => impeller_fields(ui, &mut self.impeller),
            Kind::Cavity => cavity_fields(ui, &mut self.cavity),
            Kind::Enclosure => enclosure_fields(ui, &mut self.enclosure),
            Kind::Plate => plate_fields(ui, &mut self.plate),
            Kind::Airfoil => {
                airfoil_fields(ui, p, &mut self.airfoil, &mut self.airfoil_profile);
            }
            Kind::TransonicAirfoil => {
                transonic_fields(ui, p, &mut self.transonic, &mut self.transonic_profile);
            }
            Kind::PlanarNozzle => nozzle_fields(ui, &mut self.planar),
            Kind::AxisymmetricNozzle => nozzle_fields(ui, &mut self.wedge),
            Kind::Jet => jet_fields(ui, &mut self.jet),
            Kind::Sketch => {}
            Kind::Region => self.region_fields(ui),
            Kind::Imported => self.imported.ui(ui),
            Kind::Elbow => self.elbow.ui(ui, p),
            Kind::Inside => self.inside.ui(ui, p),
            Kind::Modelled => self.modelled.ui(ui, p),
        }
    }

    /// What the case is: its drawing and the words.
    fn about_card(&self, ui: &mut Ui, look: &Look) {
        let palette = &look.palette;
        let size = egui::vec2(ui.available_width(), 104.0);
        let (well, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().rect_filled(
            well,
            layout::ROW_RADIUS,
            for_egui::color(palette.surface_window),
        );
        let at = egui::Rect::from_center_size(well.center(), egui::Vec2::splat(72.0));
        case_art::paint(ui.painter(), at, look, Art::Case(self.kind));
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr(self.kind.about())).color(for_egui::color(palette.text_secondary)),
        );
    }
}

/// A titled island of the page.
fn card<R>(ui: &mut Ui, look: &Look, title: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = &look.palette;
    Frame::NONE
        .fill(for_egui::color(p.surface_panel))
        .stroke(egui::Stroke::new(1.0, for_egui::color(p.border_subtle)))
        .corner_radius(layout::ISLAND_RADIUS)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .font(eng::panel_title())
                    .color(for_egui::color(p.text_primary)),
            );
            ui.add_space(space::SM);
            body(ui)
        })
        .inner
}

impl NewCase {
    fn region_fields(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Start from"));
            for outline in region_editor::Outline::ALL {
                if ui
                    .selectable_label(self.region.outline == outline, outline.title())
                    .clicked()
                    && self.region.outline != outline
                {
                    self.region.restart(outline);
                }
            }
            ui.add_space(space::MD);
            ui.add(
                egui::TextEdit::singleline(&mut self.region_file)
                    .frame(crate::app::field(ui))
                    .hint_text(tr("A saved sketch"))
                    .desired_width(220.0),
            );
            if ui.button(tr("Open sketch")).clicked() {
                // A refusal stays in the editor's `problem`, which the form shows below.
                let _ = self
                    .region
                    .open(std::path::Path::new(self.region_file.trim()));
            }
        });
        region_toolbar(ui, &mut self.region);
        region_canvas(ui, &mut self.region);
        region_status(ui, &self.region);
        ui.add_space(space::SM);
        let mut edit = None;
        let mut remove = None;
        let mut rename = None;
        grid(ui, "new_region_dimensions", |ui| {
            for mut d in self.region.dimensions() {
                let speed = 0.01 * d.value.abs().max(1.0);
                row(ui, &d.label, |ui| {
                    if ui
                        .add(
                            DragValue::new(&mut d.value)
                                .speed(speed)
                                .suffix(format!(" {}", d.unit))
                                .max_decimals(4),
                        )
                        .changed()
                    {
                        edit = Some((d.index, d.value));
                    }
                    if ui.small_button("✕").clicked() {
                        remove = Some(d.index);
                    }
                });
            }
            for (entity, mut name) in self.region.names() {
                row(ui, &trf("Name of edge {}", &[&entity]), |ui| {
                    let answer = ui.add(
                        egui::TextEdit::singleline(&mut name)
                            .frame(crate::app::field(ui))
                            .id_salt(("region_edge", entity))
                            .desired_width(140.0),
                    );
                    if answer.changed() {
                        rename = Some((entity, name.clone()));
                    }
                });
            }
            row(ui, tr("Size of the triangles"), |ui| {
                value(ui, &mut self.drawn.cell_size, "mm")
            });
            row(ui, tr("Inlet speed"), |ui| {
                value(ui, &mut self.drawn.speed, "m/s")
            });
            row(ui, tr("Viscosity"), |ui| {
                value(ui, &mut self.drawn.viscosity, "m²/s")
            });
            row(ui, tr("Physics"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (physics, title) in [
                        (vortia_cases::Physics::Laminar, tr("Laminar")),
                        (vortia_cases::Physics::Rans, tr("Turbulent (RANS)")),
                        (vortia_cases::Physics::Potential, tr("Potential flow")),
                    ] {
                        if ui
                            .selectable_label(self.drawn.physics == physics, title)
                            .clicked()
                        {
                            self.drawn.physics = physics;
                        }
                    }
                });
            });
            if self.drawn.physics == vortia_cases::Physics::Rans {
                row(ui, tr("Turbulence intensity"), |ui| {
                    value(ui, &mut self.drawn.intensity, "")
                });
            }
        });
        // A refused edit keeps the sketch as it was and says why above the dimensions.
        if let Some((index, v)) = edit {
            let _ = self.region.set_dimension(index, v);
        }
        if let Some(index) = remove {
            let _ = self.region.remove_dimension(index);
        }
        if let Some((entity, name)) = rename {
            let _ = self.region.rename(entity, &name);
        }
    }

    /// The body the drawn wall makes, how it is meshed and what flows through it.
    fn wall_flow(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.sketch_axisymmetric,
                true,
                tr("Revolved (5° wedge)"),
            );
            ui.selectable_value(&mut self.sketch_axisymmetric, false, tr("Planar slot"));
        });
        grid(ui, "studio_wall", |ui| {
            row(ui, tr("Blocks along the wall"), |ui| {
                ui.add(DragValue::new(&mut self.segments).speed(0.5).range(2..=400));
            });
            row(ui, tr("Cells across"), |ui| {
                count(ui, &mut self.sketched.radial_cells)
            });
            mesh_rows(ui, &mut self.sketched);
            row(ui, tr("Inlet speed"), |ui| {
                value(ui, &mut self.sketched.inlet_speed, "m/s")
            });
            row(ui, tr("Inlet temperature"), |ui| {
                value(ui, &mut self.sketched.inlet_temperature, "K")
            });
            row(ui, tr("Outlet pressure"), |ui| {
                value(ui, &mut self.sketched.outlet_pressure, "Pa")
            });
        });
    }
}

/// An editor holding the wall of `template`.
fn wall_editor(template: Template) -> RegionEditor {
    let mut editor = RegionEditor::solid(SketchEditor::new(template).sketch().clone());
    editor.wall = true;
    editor
}

/// The tools of the sketch above a drawing: the icons of the studio's ribbon in the same four
/// groups and the view's beside them, a group moving to the next line when the window is narrow.
/// What a tool needs beside the clicks (sides, radius, distance, a relation) is set under them.
pub(super) fn region_toolbar(ui: &mut Ui, editor: &mut RegionEditor) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 6.0);
        for (title, tools) in [
            (tr("Draw"), &Tool::DRAW[..]),
            (tr("Modify"), &Tool::MODIFY[..]),
            (tr("Transform"), &Tool::TRANSFORM[..]),
            (tr("Hold"), &Tool::HOLD[..]),
        ] {
            let mut pick = None;
            tool_group(ui, title, tools.len().div_ceil(2), |ui| {
                tool_columns(ui, tools, editor.tool, &mut pick);
            });
            if let Some(tool) = pick
                && editor.tool != tool
            {
                editor.set_tool(tool);
            }
        }
        tool_group(ui, tr("View"), 3, |ui| view_tools(ui, editor));
    });
    ui.horizontal_wrapped(|ui| {
        match editor.tool {
            Tool::Polygon => {
                ui.label(tr("Sides"));
                ui.add(DragValue::new(&mut editor.sides).range(3..=vortia_sketch::MAX_SIDES));
            }
            Tool::Fillet => {
                ui.label(tr("Radius"));
                ui.add(
                    DragValue::new(&mut editor.radius)
                        .speed(0.5)
                        .range(0.1..=10000.0)
                        .suffix(" mm"),
                );
            }
            Tool::Chamfer => {
                ui.label(tr("Distance"));
                ui.add(
                    DragValue::new(&mut editor.distance)
                        .speed(0.5)
                        .range(0.1..=10000.0)
                        .suffix(" mm"),
                );
            }
            Tool::Offset => {
                ui.label(tr("Distance"));
                ui.add(
                    DragValue::new(&mut editor.offset)
                        .speed(0.5)
                        .range(0.1..=10000.0)
                        .suffix(" mm"),
                );
            }
            Tool::Array => {
                let (columns, rows, dx, dy) = &mut editor.array;
                ui.label(tr("Columns"));
                ui.add(DragValue::new(columns).range(1..=100));
                ui.label(tr("Rows"));
                ui.add(DragValue::new(rows).range(1..=100));
                ui.label(tr("Step x"));
                ui.add(DragValue::new(dx).suffix(" mm"));
                ui.label(tr("Step y"));
                ui.add(DragValue::new(dy).suffix(" mm"));
            }
            Tool::Polar => {
                ui.label(tr("Copies"));
                ui.add(DragValue::new(&mut editor.around).range(2..=360));
            }
            Tool::Dimension => {
                for (measure, label) in [
                    (Measure::Distance, tr("Distance")),
                    (Measure::Along, tr("Along x")),
                    (Measure::Height, tr("Height")),
                ] {
                    ui.selectable_value(&mut editor.measure, measure, label);
                }
            }
            Tool::Constrain => {
                for relation in region_editor::Relation::ALL {
                    if small_tool(
                        ui,
                        relation.icon(),
                        relation.title(),
                        editor.relation == relation,
                    )
                    .clicked()
                        && editor.relation != relation
                    {
                        editor.relation = relation;
                        editor.cancel();
                    }
                }
            }
            _ => {}
        }
        ui.add_space(space::MD);
        ui.label(tr("Grid"));
        ui.add(
            DragValue::new(&mut editor.grid)
                .speed(0.5)
                .range(0.0..=1000.0)
                .suffix(" mm"),
        );
    });
    ui.horizontal_wrapped(|ui| {
        command_line(ui, editor);
        ui.add(
            egui::Label::new(
                egui::RichText::new(editor.tool.hint(editor.progress(), editor.relation)).weak(),
            )
            .wrap(),
        );
    });
}

/// A named group of tools, `columns` icons wide.
fn tool_group(ui: &mut Ui, title: &str, columns: usize, tools: impl FnOnce(&mut Ui)) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let ink = ui.visuals().weak_text_color();
    let named = ui
        .painter()
        .layout_no_wrap(title.to_owned(), font.clone(), ink)
        .size()
        .x;
    let width = (columns as f32 * 32.0).max(named + 4.0);
    ui.allocate_ui(egui::vec2(width, 70.0), |ui| {
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
            ui.allocate_ui(egui::vec2(width, 52.0), |ui| {
                ui.set_min_height(52.0);
                ui.horizontal_top(tools);
            });
            ui.label(egui::RichText::new(title).font(font).color(ink));
        });
    });
}

/// Snaps, ortho, the view and the history, as icons.
fn view_tools(ui: &mut Ui, editor: &mut RegionEditor) {
    ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
    ui.vertical(|ui| {
        if small_tool(ui, "snap", tr("Object snap"), editor.snaps).clicked() {
            editor.snaps = !editor.snaps;
        }
        if small_tool(ui, "ortho", tr("Ortho"), editor.ortho).clicked() {
            editor.ortho = !editor.ortho;
        }
    });
    ui.vertical(|ui| {
        if small_tool(ui, "fit", tr("Fit view"), false).clicked() {
            editor.fit();
        }
    });
    ui.vertical(|ui| {
        ui.add_enabled_ui(editor.can_undo(), |ui| {
            if small_tool(ui, "undo", tr("Undo"), false).clicked() {
                editor.undo();
            }
        });
        ui.add_enabled_ui(editor.can_redo(), |ui| {
            if small_tool(ui, "redo", tr("Redo"), false).clicked() {
                editor.redo();
            }
        });
    });
}

/// The field a tool, a point or a size is typed in; Enter sends it.
pub(super) fn command_line(ui: &mut Ui, editor: &mut RegionEditor) {
    let field = ui.add(
        egui::TextEdit::singleline(&mut editor.command)
            .frame(crate::app::field(ui))
            .hint_text(tr("Command or x,y"))
            .desired_width(180.0),
    );
    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        editor.run_command();
        field.request_focus();
    }
}

/// What is wrong or missing in the drawing, and how much of it is still free to move.
pub(super) fn region_status(ui: &mut Ui, editor: &RegionEditor) {
    if let Some(problem) = &editor.problem {
        ui.colored_label(ui.visuals().error_fg_color, problem);
    } else if let Some(why) = editor.open_because() {
        ui.colored_label(ui.visuals().warn_fg_color, why);
    } else if let Some(missing) = editor.missing() {
        ui.colored_label(ui.visuals().warn_fg_color, missing);
    }
    if let Some(free) = editor.freedom() {
        let text = if free == 0 {
            tr("Fully defined: nothing can move.").to_owned()
        } else {
            trf(
                "{} degrees of freedom: dimension or constrain more.",
                &[&free],
            )
        };
        ui.label(egui::RichText::new(text).weak());
    }
}

/// The tools in columns of two rows of icons.
pub(in crate::app) fn tool_columns(
    ui: &mut Ui,
    tools: &[Tool],
    active: Tool,
    pick: &mut Option<Tool>,
) {
    ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
    for column in tools.chunks(2) {
        ui.vertical(|ui| {
            for &tool in column {
                if small_tool(ui, tool.icon(), tool.title(), active == tool).clicked() {
                    *pick = Some(tool);
                }
            }
        });
    }
}

/// An icon button of the ribbon, named when pointed at.
pub(in crate::app) fn small_tool(
    ui: &mut Ui,
    icon: &str,
    title: &str,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(31.0, 25.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, title));
    let visuals = ui.visuals();
    let (ink, accent) = (visuals.text_color(), visuals.hyperlink_color);
    let painter = ui.painter();
    if active {
        painter.rect(
            rect,
            6.0,
            visuals.selection.bg_fill,
            egui::Stroke::new(1.0, accent),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, 6.0, visuals.widgets.hovered.weak_bg_fill);
    }
    let square = egui::Rect::from_center_size(rect.center(), egui::vec2(20.0, 20.0));
    let ink = if ui.is_enabled() {
        ink
    } else {
        ink.gamma_multiply(0.4)
    };
    let look = Look::new(crate::app::palette(ui.ctx()));
    crate::cad_icons::paint(painter, square, &look, icon, ink);
    response.on_hover_text(title)
}

/// The drawing of the region, which the tool in use acts on: each edge is in the colour of what
/// its name makes it, with the name beside it.
pub(super) fn region_canvas(ui: &mut Ui, editor: &mut RegionEditor) {
    let width = ui.available_width().clamp(240.0, 1100.0);
    region_canvas_in(ui, editor, egui::vec2(width, 440.0));
}

/// The step the grid is drawn at: `grid` millimetres, grown by 2, 2.5 and 2 again (so 1, 2.5, 5,
/// 10, 25…) until its dots are at least 10 points apart at `scale` points to the millimetre.
fn grid_step(grid: f64, scale: f64) -> f64 {
    const MIN_GAP: f64 = 10.0;
    if !(grid > 0.0 && grid.is_finite() && scale > 0.0 && scale.is_finite()) {
        return grid;
    }
    let mut step = grid;
    let mut grow = [2.0, 2.5, 2.0].into_iter().cycle();
    while step * scale < MIN_GAP && step.is_finite() && step < 1e9 {
        step *= grow.next().unwrap_or(2.0);
    }
    step
}

/// The grid as a CAD draws it: dots at the step, a faint line at every fifth, and a step that
/// grows by 1, 2.5, 5 as the drawing is zoomed out, so the dots never crowd into a grey wash.
fn draw_grid(
    painter: &egui::Painter,
    canvas: &Canvas,
    visuals: &egui::Visuals,
    rect: egui::Rect,
    grid: f64,
) {
    const MAJOR: i64 = 5;
    let step = grid_step(grid, 1.0 / canvas.millimetres(1.0));
    if !(step > 0.0 && step.is_finite()) {
        return;
    }
    let (x0, y1) = canvas.to_world(f64::from(rect.left()), f64::from(rect.top()));
    let (x1, y0) = canvas.to_world(f64::from(rect.right()), f64::from(rect.bottom()));
    let screen = |x: f64, y: f64| {
        let (px, py) = canvas.to_screen(x, y);
        egui::pos2(px as f32, py as f32)
    };
    let dots = visuals.weak_text_color().gamma_multiply(0.45);
    let lines = egui::Stroke::new(1.0, visuals.weak_text_color().gamma_multiply(0.14));
    let (first_x, first_y) = ((x0 / step).ceil() as i64, (y0 / step).ceil() as i64);
    let (last_x, last_y) = ((x1 / step).floor() as i64, (y1 / step).floor() as i64);
    if last_x.saturating_sub(first_x) > 400 || last_y.saturating_sub(first_y) > 400 {
        return;
    }
    for ix in first_x..=last_x {
        if ix % MAJOR == 0 {
            let x = screen(ix as f64 * step, 0.0).x;
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                lines,
            );
        }
    }
    for iy in first_y..=last_y {
        if iy % MAJOR == 0 {
            let y = screen(0.0, iy as f64 * step).y;
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                lines,
            );
        }
    }
    for ix in first_x..=last_x {
        for iy in first_y..=last_y {
            if ix % MAJOR != 0 && iy % MAJOR != 0 {
                painter.circle_filled(screen(ix as f64 * step, iy as f64 * step), 0.9, dots);
            }
        }
    }
}

/// The drawing, in a box of `size`; where the pointer is over it, in millimetres.
pub(super) fn region_canvas_in(
    ui: &mut Ui,
    editor: &mut RegionEditor,
    size: egui::Vec2,
) -> Option<(f64, f64)> {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let canvas = Canvas::new(
        f64::from(rect.left()),
        f64::from(rect.top()),
        f64::from(rect.width()),
        f64::from(rect.height()),
        editor.view,
    );
    let tolerance = canvas.millimetres(8.0);
    let world = |p: egui::Pos2| canvas.to_world(f64::from(p.x), f64::from(p.y));
    let screen = |x: f64, y: f64| {
        let (px, py) = canvas.to_screen(x, y);
        egui::pos2(px as f32, py as f32)
    };
    if let Some(p) = response.hover_pos() {
        editor.pointer = Some(world(p));
        // Two fingers slide the drawing; a pinch or the wheel zooms about the pointer.
        let gesture = crate::gestures::read(ui, 0.003);
        if gesture.pan != egui::Vec2::ZERO {
            editor.pan(
                -canvas.millimetres(f64::from(gesture.pan.x)),
                canvas.millimetres(f64::from(gesture.pan.y)),
            );
        }
        if (gesture.zoom - 1.0).abs() > 1.0e-6 {
            editor.zoom(world(p), 1.0 / f64::from(gesture.zoom));
        }
    }
    if response.dragged_by(egui::PointerButton::Middle) {
        let by = response.drag_delta();
        editor.pan(
            -canvas.millimetres(f64::from(by.x)),
            canvas.millimetres(f64::from(by.y)),
        );
    }
    if let Some(p) = response.interact_pointer_pos() {
        let (x, y) = world(p);
        if response.drag_started_by(egui::PointerButton::Primary) {
            editor.begin_drag(x, y, tolerance);
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            editor.drag_to(x, y);
        }
        if response.clicked() {
            editor.click(x, y, tolerance);
        }
    }
    if response.drag_stopped() {
        editor.end_drag();
    }
    if response.secondary_clicked()
        || (response.hovered() && ui.input(|i| i.key_pressed(egui::Key::Escape)))
    {
        editor.cancel();
    }
    if response.hovered() {
        let redo = egui::KeyboardShortcut::new(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::Z,
        );
        let undo = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z);
        // Redo first: Ctrl+Shift+Z also satisfies a Ctrl+Z that does not mind extra modifiers.
        if ui.input_mut(|i| i.consume_shortcut(&redo)) {
            editor.redo();
        } else if ui.input_mut(|i| i.consume_shortcut(&undo)) {
            editor.undo();
        }
    }
    let painter = ui.painter_at(rect);
    let visuals = ui.visuals().clone();
    painter.rect_filled(rect, 12.0, visuals.extreme_bg_color);
    painter.rect_stroke(
        rect,
        12.0,
        visuals.widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    if editor.grid > 0.0 {
        draw_grid(&painter, &canvas, &visuals, rect, editor.grid);
    }
    // The axes through the origin, faint, so the drawing has a place to be measured from.
    let axis = egui::Stroke::new(1.0, visuals.weak_text_color().gamma_multiply(0.3));
    let origin = screen(0.0, 0.0);
    if rect.x_range().contains(origin.x) {
        painter.line_segment(
            [
                egui::pos2(origin.x, rect.top()),
                egui::pos2(origin.x, rect.bottom()),
            ],
            axis,
        );
    }
    if rect.y_range().contains(origin.y) {
        painter.line_segment(
            [
                egui::pos2(rect.left(), origin.y),
                egui::pos2(rect.right(), origin.y),
            ],
            axis,
        );
    }
    // Where the axes meet: x to the right, y up, each as long as a thumb.
    if rect.contains(origin) {
        let arm = 26.0;
        for (to, tint, name) in [
            (
                egui::vec2(arm, 0.0),
                egui::Color32::from_rgb(0xd0, 0x4a, 0x4a),
                "x",
            ),
            (
                egui::vec2(0.0, -arm),
                egui::Color32::from_rgb(0x3f, 0xa3, 0x5b),
                "y",
            ),
        ] {
            painter.line_segment([origin, origin + to], egui::Stroke::new(2.0, tint));
            painter.text(
                origin + to * 1.0 + to.normalized() * 8.0,
                egui::Align2::CENTER_CENTER,
                name,
                egui::FontId::proportional(11.0),
                tint,
            );
        }
    }
    if response.hovered()
        && ui.ctx().memory(|m| m.focused().is_none())
        && ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
    {
        editor.delete_selection();
    }
    if response.hovered()
        && ui.ctx().memory(|m| m.focused().is_none())
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A))
    {
        editor.select_all();
    }
    let edges = editor.drawing();
    let lines: Vec<Vec<egui::Pos2>> = edges
        .iter()
        .map(|e| e.points.iter().map(|&(x, y)| screen(x, y)).collect())
        .collect();
    let colour_of = |patch: &str| match Role::of(patch) {
        Role::Inlet => visuals.selection.stroke.color,
        Role::Outlet => visuals.warn_fg_color,
        Role::Symmetry => visuals.weak_text_color(),
        Role::Wall => visuals.text_color(),
    };
    for (i, (edge, line)) in edges.iter().zip(&lines).enumerate() {
        // What is picked for a transform has a wide soft line under it.
        if editor.selection.contains(&i) {
            painter.add(egui::Shape::line(
                line.clone(),
                egui::Stroke::new(8.0, visuals.selection.stroke.color.gamma_multiply(0.35)),
            ));
        }
        painter.add(egui::Shape::line(
            line.clone(),
            egui::Stroke::new(2.0, colour_of(&edge.patch)),
        ));
    }
    // The middle of the drawing, which what is written beside an edge keeps away from.
    let points_on_screen: Vec<egui::Pos2> = lines.iter().flatten().copied().collect();
    let centre = if points_on_screen.is_empty() {
        rect.center()
    } else {
        let n = points_on_screen.len() as f32;
        egui::pos2(
            points_on_screen.iter().map(|p| p.x).sum::<f32>() / n,
            points_on_screen.iter().map(|p| p.y).sum::<f32>() / n,
        )
    };
    for (x, y, fixed) in editor.points() {
        let c = screen(x, y);
        if fixed {
            painter.rect_filled(
                egui::Rect::from_center_size(c, egui::vec2(7.0, 7.0)),
                1.0,
                visuals.selection.stroke.color,
            );
        } else {
            painter.circle_filled(c, 3.5, visuals.selection.stroke.color);
        }
    }
    // What each constraint holds, marked where it holds: a chip on the inner side of the nearest
    // edge, and the next one along when two hold the same place.
    let mut chips: Vec<egui::Rect> = Vec::new();
    // On a drawing too small for them the chips would hide it.
    let span = points_on_screen
        .iter()
        .fold(egui::Rect::NOTHING, |mut r, p| {
            r.extend_with(*p);
            r
        });
    let roomy = span.width().max(span.height()) > 160.0;
    for marker in editor.markers().into_iter().filter(|_| roomy) {
        let at = screen(marker.at.0, marker.at.1);
        let (along, inward) = side_of(&lines, at, centre);
        let mut chip = egui::Rect::from_center_size(at + inward * 13.0, egui::vec2(18.0, 18.0));
        for _ in 0..6 {
            if !chips.iter().any(|c| c.expand(1.0).intersects(chip)) {
                break;
            }
            chip = chip.translate(along * 19.0);
        }
        chips.push(chip);
        painter.rect_filled(chip, 4.0, visuals.extreme_bg_color);
        painter.rect_stroke(
            chip,
            4.0,
            egui::Stroke::new(1.0, visuals.warn_fg_color),
            egui::StrokeKind::Inside,
        );
        super::paint_icon(
            &painter,
            chip.shrink(2.5),
            marker.relation.icon(),
            visuals.warn_fg_color,
        );
    }
    // Only an edge with a name of its own is labelled: every other one is a plain wall. The
    // name sits in a pill on the outer side of its edge, pushed further out where it would
    // cover another name or a chip.
    let mut taken = chips;
    let mut named: Vec<&str> = Vec::new();
    for (edge, line) in edges.iter().zip(&lines) {
        // One name for each patch is enough: the edges of a block are all `block`.
        if edge.patch == vortia_sketch::DEFAULT_PATCH || named.contains(&edge.patch.as_str()) {
            continue;
        }
        named.push(&edge.patch);
        let Some((x, y)) = edge.middle() else {
            continue;
        };
        let colour = colour_of(&edge.patch);
        let galley =
            painter.layout_no_wrap(edge.patch.clone(), egui::FontId::proportional(11.5), colour);
        let pill = galley.size() + egui::vec2(12.0, 6.0);
        let mid = screen(x, y);
        let outward = outward_of(line, mid, centre);
        let reach = outward.x.abs() * pill.x / 2.0 + outward.y.abs() * pill.y / 2.0 + 7.0;
        let mut at = mid + outward * reach;
        let mut label = egui::Rect::from_center_size(at, pill);
        for _ in 0..6 {
            if !taken.iter().any(|t| t.expand(2.0).intersects(label)) {
                break;
            }
            at += outward * (pill.y + 4.0);
            label = egui::Rect::from_center_size(at, pill);
        }
        // Inside the drawing, whatever side of the edge that leaves it on.
        let room = rect.shrink(4.0);
        label = label.translate(egui::vec2(
            (room.left() - label.left()).max(0.0) - (label.right() - room.right()).max(0.0),
            (room.top() - label.top()).max(0.0) - (label.bottom() - room.bottom()).max(0.0),
        ));
        taken.push(label);
        painter.rect_filled(label, 5.0, visuals.extreme_bg_color.gamma_multiply(0.92));
        painter.rect_stroke(
            label,
            5.0,
            egui::Stroke::new(1.0, colour.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
        painter.galley(label.center() - galley.size() / 2.0, galley, colour);
    }
    // A window to the right is solid and takes what it holds; to the left, dashed, what it
    // crosses.
    if let Some(marquee) = &editor.marquee {
        let mut outline: Vec<_> = marquee
            .outline()
            .iter()
            .map(|&(x, y)| screen(x, y))
            .collect();
        if outline.len() > 2 {
            let colour = if marquee.crossing() {
                egui::Color32::from_rgb(72, 199, 116)
            } else {
                visuals.selection.stroke.color
            };
            if !marquee.lasso {
                painter.rect_filled(
                    egui::Rect::from_points(&outline),
                    0.0,
                    colour.gamma_multiply(0.12),
                );
            }
            if let Some(&first) = outline.first() {
                outline.push(first);
            }
            let stroke = egui::Stroke::new(1.2, colour);
            if marquee.crossing() {
                painter.extend(egui::Shape::dashed_line(&outline, stroke, 6.0, 4.0));
            } else {
                painter.add(egui::Shape::line(outline, stroke));
            }
        }
    }
    dimensions::show(ui, editor, &canvas, rect);
    // The distance being measured, written beside the line.
    if editor.tool == Tool::Measure
        && let &[a, b, ..] = editor.picked()
    {
        let ink = visuals.warn_fg_color;
        painter.line_segment(
            [screen(a.0, a.1), screen(b.0, b.1)],
            egui::Stroke::new(1.5, ink),
        );
        let text = format!(
            "{:.3} mm   Δx {:.3}   Δy {:.3}",
            (b.0 - a.0).hypot(b.1 - a.1),
            b.0 - a.0,
            b.1 - a.1
        );
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), ink);
        let middle = screen((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0) - egui::vec2(0.0, 16.0);
        let pill = egui::Rect::from_center_size(middle, galley.size() + egui::vec2(12.0, 6.0));
        painter.rect_filled(pill, 5.0, visuals.extreme_bg_color);
        painter.galley(pill.center() - galley.size() / 2.0, galley, ink);
    }
    // What the tool has been given, and the shape it would make where the pointer is.
    for &picked in editor.picked() {
        painter.circle_stroke(
            screen(picked.0, picked.1),
            5.0,
            egui::Stroke::new(1.5, visuals.warn_fg_color),
        );
    }
    if let Some(p) = response.hover_pos() {
        let (hx, hy) = editor.landing(world(p).0, world(p).1, tolerance);
        let stroke = egui::Stroke::new(1.5, visuals.warn_fg_color.gamma_multiply(0.8));
        for shape in editor.preview((hx, hy)) {
            let line: Vec<_> = shape.iter().map(|&(x, y)| screen(x, y)).collect();
            painter.add(egui::Shape::line(line, stroke));
        }
        if !matches!(
            editor.tool,
            Tool::Select | Tool::Delete | Tool::Trim | Tool::Extend | Tool::Offset
        ) {
            let (px, py) = world(p);
            match editor.snap_hit(px, py, tolerance) {
                Some((x, y, kind)) => snap_mark(&painter, screen(x, y), kind, stroke.color),
                None => {
                    painter.circle_stroke(screen(hx, hy), 4.0, stroke);
                }
            }
        }
    }
    response.hover_pos().map(world)
}

/// The sign of an object snap, with its name beside it.
fn snap_mark(
    painter: &egui::Painter,
    at: egui::Pos2,
    kind: region_editor::SnapKind,
    colour: egui::Color32,
) {
    use region_editor::SnapKind;
    const R: f32 = 6.0;
    let stroke = egui::Stroke::new(2.0, colour);
    let corner = |dx: f32, dy: f32| at + egui::vec2(dx * R, dy * R);
    let closed = |points: Vec<egui::Pos2>| egui::Shape::closed_line(points, stroke);
    match kind {
        SnapKind::End => {
            painter.add(closed(vec![
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ]));
        }
        SnapKind::Midpoint => {
            painter.add(closed(vec![
                corner(0.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ]));
        }
        SnapKind::Quadrant => {
            painter.add(closed(vec![
                corner(0.0, -1.0),
                corner(1.0, 0.0),
                corner(0.0, 1.0),
                corner(-1.0, 0.0),
            ]));
        }
        SnapKind::Intersection => {
            painter.line_segment([corner(-1.0, -1.0), corner(1.0, 1.0)], stroke);
            painter.line_segment([corner(-1.0, 1.0), corner(1.0, -1.0)], stroke);
        }
    }
    painter.text(
        at + egui::vec2(R + 4.0, R + 2.0),
        egui::Align2::LEFT_TOP,
        kind.title(),
        egui::FontId::proportional(11.0),
        colour,
    );
}

/// The unit direction from `from` to `to`; none when they are the same point.
fn unit(from: egui::Pos2, to: egui::Pos2) -> Option<egui::Vec2> {
    let d = to - from;
    (d.length() > 1.0e-3).then(|| d.normalized())
}

/// Which way is out of the drawing at `mid` on `line`: the normal of the edge, turned to face
/// away from the middle of the drawing.
fn outward_of(line: &[egui::Pos2], mid: egui::Pos2, centre: egui::Pos2) -> egui::Vec2 {
    let chord = line
        .first()
        .zip(line.last())
        .and_then(|(a, b)| unit(*a, *b));
    let away = unit(centre, mid);
    match (chord, away) {
        (Some(d), Some(away)) => {
            let n = egui::vec2(-d.y, d.x);
            if n.dot(away) < 0.0 { -n } else { n }
        }
        (Some(d), None) => egui::vec2(-d.y, d.x),
        (None, Some(away)) => away,
        (None, None) => egui::vec2(0.0, -1.0),
    }
}

/// The direction of the edge nearest `at` and the normal of it that faces the middle of the
/// drawing, for what is set on the inner side of an edge.
fn side_of(
    lines: &[Vec<egui::Pos2>],
    at: egui::Pos2,
    centre: egui::Pos2,
) -> (egui::Vec2, egui::Vec2) {
    let mut best: Option<(f32, egui::Vec2)> = None;
    for line in lines {
        for pair in line.windows(2) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            let ab = b - a;
            let len2 = ab.length_sq();
            let t = if len2 > 0.0 {
                ((at - a).dot(ab) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = (at - (a + ab * t)).length();
            if best.is_none_or(|(near, _)| d < near)
                && let Some(dir) = unit(a, b)
            {
                best = Some((d, dir));
            }
        }
    }
    let along = best.map_or(egui::vec2(1.0, 0.0), |(_, d)| d);
    let n = egui::vec2(-along.y, along.x);
    let inward = unit(at, centre).map_or(n, |to| if n.dot(to) < 0.0 { -n } else { n });
    (along, inward)
}

/// A grid of settings in the engineering suite's measure: the labels in a column of their own,
/// wrapping when long, and the controls starting at one x. In a narrow panel (a studio's side
/// panel) the label goes above its control instead, so nothing is squeezed or cut off.
pub(super) fn grid<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    rows: impl FnOnce(&mut Ui) -> R,
) -> R {
    let stacked = ui.available_width() < STACK_BELOW;
    let flag = egui::Id::NULL.with("new_grid_stacked");
    ui.data_mut(|d| d.insert_temp(flag, stacked));
    let answer = egui::Grid::new(id)
        .num_columns(if stacked { 1 } else { 2 })
        .min_col_width(if stacked {
            ui.available_width()
        } else {
            layout::PROPERTY_LABEL
        })
        .max_col_width(if stacked { f32::INFINITY } else { 176.0 })
        .min_row_height(layout::PROPERTY_ROW)
        .spacing([10.0, if stacked { 4.0 } else { 2.0 }])
        .show(ui, rows)
        .inner;
    ui.data_mut(|d| d.insert_temp(flag, false));
    answer
}

/// The width of room under which a grid of settings stacks its labels over its controls.
const STACK_BELOW: f32 = 330.0;

/// A setting: its label (secondary ink) and its control.
pub(super) fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let stacked = ui
        .data(|d| d.get_temp::<bool>(egui::Id::NULL.with("new_grid_stacked")))
        .unwrap_or(false);
    ui.label(RichText::new(label).weak());
    if stacked {
        ui.end_row();
    }
    add(ui);
    ui.end_row();
}

/// A number too small for the decimals a field has room for, like the viscosity of water, is written
/// with an exponent: with decimals it read 0.
pub(super) fn tiny(v: f64) -> Option<String> {
    (v != 0.0 && v.abs() < 1e-3).then(|| {
        let six_digits = format!("{v:.5e}").parse().unwrap_or(v);
        format!("{six_digits:e}")
    })
}

pub(super) fn value(ui: &mut Ui, v: &mut f64, unit: &str) {
    let field = if tiny(*v).is_some() {
        // Steps in proportion to the number: a fixed one jumped over it.
        let speed = 0.01 * v.abs();
        DragValue::new(v)
            .speed(speed)
            .max_decimals(15)
            .custom_formatter(|v, _| tiny(v).unwrap_or_else(|| format!("{v}")))
    } else {
        let speed = 0.01 * v.abs().max(0.001);
        DragValue::new(v).speed(speed).max_decimals(6)
    };
    ui.add(field.suffix(format!(" {unit}")));
}

fn count(ui: &mut Ui, v: &mut usize) {
    ui.add(DragValue::new(v).speed(0.2).range(1..=10_000));
}

fn channel_fields(ui: &mut Ui, c: &mut Channel) {
    grid(ui, "new_channel", |ui| {
        row(ui, tr("Length"), |ui| value(ui, &mut c.length, "m"));
        row(ui, tr("Height"), |ui| value(ui, &mut c.height, "m"));
        row(ui, tr("Cells along"), |ui| count(ui, &mut c.cells_x));
        row(ui, tr("Cells across"), |ui| count(ui, &mut c.cells_y));
        row(ui, tr("Inlet speed"), |ui| value(ui, &mut c.speed, "m/s"));
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut c.viscosity, "m²/s")
        });
    });
}

fn cavity_fields(ui: &mut Ui, c: &mut Cavity) {
    grid(ui, "new_cavity", |ui| {
        row(ui, tr("Side"), |ui| value(ui, &mut c.side, "m"));
        row(ui, tr("Cells along a side"), |ui| count(ui, &mut c.cells));
        row(ui, tr("Lid speed"), |ui| value(ui, &mut c.lid_speed, "m/s"));
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut c.viscosity, "m²/s")
        });
    });
}

fn duct_fields(ui: &mut Ui, d: &mut Duct) {
    grid(ui, "new_duct", |ui| {
        row(ui, tr("Section"), |ui| {
            for (section, title) in [
                (DuctSection::Pipe, tr("Round pipe")),
                (DuctSection::Channel, tr("Between plates")),
            ] {
                if ui.selectable_label(d.section == section, title).clicked()
                    && d.section != section
                {
                    // The same hydraulic diameter, so the same flow.
                    let hydraulic = d.hydraulic_diameter();
                    d.section = section;
                    d.width *= hydraulic / d.hydraulic_diameter();
                }
            }
        });
        let width = match d.section {
            DuctSection::Pipe => tr("Diameter"),
            DuctSection::Channel => tr("Distance between the plates"),
        };
        row(ui, width, |ui| value(ui, &mut d.width, "m"));
        row(ui, tr("Length"), |ui| value(ui, &mut d.length, "m"));
        row(ui, tr("Speed"), |ui| value(ui, &mut d.speed, "m/s"));
        row(ui, tr("Inlet temperature"), |ui| {
            value(ui, &mut d.inlet_temperature, "K")
        });
        row(ui, tr("Wall"), |ui| {
            let held = matches!(d.wall, DuctWall::Temperature(_));
            if ui.selectable_label(held, tr("Fixed temperature")).clicked() && !held {
                d.wall = DuctWall::Temperature(d.inlet_temperature + 20.0);
            }
            if ui.selectable_label(!held, tr("Heat flux")).clicked() && held {
                d.wall = DuctWall::HeatFlux(10_000.0);
            }
        });
        match &mut d.wall {
            DuctWall::Temperature(t) => row(ui, tr("Temperature"), |ui| value(ui, t, "K")),
            DuctWall::HeatFlux(q) => row(ui, tr("Heat flux"), |ui| value(ui, q, "W/m²")),
        }
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut d.viscosity, "m²/s")
        });
        row(ui, tr("Prandtl number"), |ui| value(ui, &mut d.prandtl, ""));
        row(ui, tr("Heat capacity per volume"), |ui| {
            value(ui, &mut d.rho_cp, "J/(m³·K)")
        });
        row(ui, tr("Cells along"), |ui| count(ui, &mut d.cells_x));
        if !d.is_laminar() {
            row(ui, tr("First cell y+"), |ui| value(ui, &mut d.y_plus, ""));
        }
        let reynolds = d.reynolds();
        if reynolds.is_finite() {
            row(ui, tr("Reynolds number"), |ui| {
                ui.label(rounded(reynolds));
            });
        }
    });
}

/// Three digits, written out up to a million: `99.7`, `23000`.
pub(super) fn rounded(v: f64) -> String {
    if !(1.0..1.0e6).contains(&v) {
        return format!("{v:.2e}");
    }
    let digit = 10.0_f64.powf(v.log10().floor() - 2.0);
    let places = usize::from(v < 100.0) + usize::from(v < 10.0);
    format!("{:.places$}", (v / digit).round() * digit)
}

fn tube_bank_fields(ui: &mut Ui, b: &mut TubeBank) {
    grid(ui, "new_tube_bank", |ui| {
        row(ui, tr("Arrangement"), |ui| {
            for (arrangement, title) in [
                (TubeArrangement::Staggered, tr("Staggered")),
                (TubeArrangement::InLine, tr("In line")),
            ] {
                ui.selectable_value(&mut b.arrangement, arrangement, title);
            }
        });
        row(ui, tr("Time"), |ui| {
            let steady = b.in_time.is_none();
            if ui.selectable_label(steady, tr("Steady")).clicked() {
                b.in_time = None;
            }
            if ui.selectable_label(!steady, tr("In time")).clicked() && steady {
                b.in_time = Some(InTime::default());
            }
        });
        if let Some(mut duration) = b.duration() {
            row(ui, tr("Duration"), |ui| {
                let before = duration;
                value(ui, &mut duration, "s");
                if duration != before
                    && let Some(time) = &mut b.in_time
                {
                    time.duration = Some(duration);
                }
            });
        }
        row(ui, tr("Tube diameter"), |ui| {
            value(ui, &mut b.diameter, "m")
        });
        row(ui, tr("Between tubes of a row"), |ui| {
            value(ui, &mut b.transverse_pitch, "m")
        });
        row(ui, tr("Between rows"), |ui| {
            value(ui, &mut b.longitudinal_pitch, "m")
        });
        row(ui, tr("Speed ahead of the tubes"), |ui| {
            value(ui, &mut b.speed, "m/s")
        });
        row(ui, tr("Fluid temperature"), |ui| {
            value(ui, &mut b.bulk_temperature, "K")
        });
        row(ui, tr("Tubes"), |ui| {
            let held = matches!(b.wall, TubeWall::Temperature(_));
            if ui.selectable_label(held, tr("Fixed temperature")).clicked() && !held {
                b.wall = TubeWall::Temperature(b.bulk_temperature + 100.0);
            }
            if ui.selectable_label(!held, tr("Heat flux")).clicked() && held {
                b.wall = TubeWall::HeatFlux(10_000.0);
            }
        });
        match &mut b.wall {
            TubeWall::Temperature(t) => row(ui, tr("Temperature"), |ui| value(ui, t, "K")),
            TubeWall::HeatFlux(q) => row(ui, tr("Heat flux"), |ui| value(ui, q, "W/m²")),
        }
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut b.viscosity, "m²/s")
        });
        row(ui, tr("Prandtl number"), |ui| value(ui, &mut b.prandtl, ""));
        row(ui, tr("Heat capacity per volume"), |ui| {
            value(ui, &mut b.rho_cp, "J/(m³·K)")
        });
        row(ui, tr("Cells around half a tube"), |ui| {
            count(ui, &mut b.cells_around)
        });
        if !b.is_laminar() {
            row(ui, tr("First cell y+"), |ui| value(ui, &mut b.y_plus, ""));
        }
        let reynolds = b.reynolds();
        if reynolds.is_finite() {
            row(ui, tr("Reynolds number"), |ui| {
                ui.label(rounded(reynolds));
            });
        }
    });
}

/// Whether to solve one of the `parts` a turn is made of, which all have the same flow.
fn only_a_part(ui: &mut Ui, only: &mut bool, parts: usize) {
    if parts < 2 {
        *only = false;
        return;
    }
    row(ui, tr("Only the part that repeats"), |ui| {
        ui.checkbox(only, format!("1/{parts}"));
    });
}

fn stirred_tank_fields(ui: &mut Ui, t: &mut StirredTank) {
    // None is a number of blades too: a cylinder that turns.
    let some = |ui: &mut Ui, v: &mut usize| {
        let before = *v;
        ui.add(DragValue::new(v).speed(0.1).range(0..=24));
        // One alone would leave the rotor out of balance and the mesh without its other side.
        if *v == 1 {
            *v = if before > 1 { 0 } else { 2 };
        }
    };
    let before = t.clone();
    grid(ui, "new_stirred_tank", |ui| {
        row(ui, tr("What is solved"), |ui| {
            let mut whole = t.whole.is_some();
            ui.selectable_value(&mut whole, false, tr("A section, in 2D"));
            ui.selectable_value(&mut whole, true, tr("The whole tank, in 3D"));
            t.set_whole(whole);
        });
        if t.whole.is_some() {
            row(ui, tr("Turbine"), |ui| {
                let mut pitched = t.is_pitched();
                ui.selectable_value(&mut pitched, false, tr("With a disc"));
                ui.selectable_value(&mut pitched, true, tr("Pitched blades"));
                t.set_pitched(pitched);
            });
        }
        row(ui, tr("The blades"), |ui| {
            let mut moving = t.moving.is_some();
            ui.selectable_value(&mut moving, false, tr("Still, in one position"));
            ui.selectable_value(&mut moving, true, tr("Turning in time"));
            t.moving = moving.then(|| t.moving.unwrap_or_default());
        });
        if let Some(moving) = &mut t.moving {
            // Blades that go past the baffles need all of them.
            t.passage = false;
            row(ui, tr("Revolutions"), |ui| {
                value(ui, &mut moving.revolutions, "")
            });
        } else {
            let parts = t.repeats();
            only_a_part(ui, &mut t.passage, parts);
        }
        row(ui, tr("Tank diameter"), |ui| {
            value(ui, &mut t.tank_diameter, "m")
        });
        row(ui, tr("Rotor diameter"), |ui| {
            value(ui, &mut t.rotor_diameter, "m")
        });
        if let Some(whole) = &mut t.whole {
            // A turbine is nothing without its blades.
            t.blades = t.blades.max(2);
            row(ui, tr("Liquid depth"), |ui| {
                value(ui, &mut whole.liquid_height, "m")
            });
            row(ui, tr("Turbine above the bottom"), |ui| {
                value(ui, &mut whole.clearance, "m")
            });
            if let Some(pitch) = &mut whole.pitch {
                row(ui, tr("Blade pitch"), |ui| value(ui, pitch, "°"));
            } else {
                row(ui, tr("Disc diameter"), |ui| {
                    value(ui, &mut whole.disc_diameter, "m")
                });
                row(ui, tr("Disc thickness"), |ui| {
                    value(ui, &mut whole.disc_thickness, "m")
                });
                row(ui, tr("Blade length"), |ui| {
                    value(ui, &mut whole.blade_length, "m")
                });
            }
            // A pitched blade is measured along itself.
            let across = if whole.pitch.is_some() {
                tr("Blade width")
            } else {
                tr("Blade height")
            };
            row(ui, across, |ui| value(ui, &mut whole.blade_height, "m"));
        }
        row(ui, tr("Blades"), |ui| some(ui, &mut t.blades));
        if t.blades > 0 {
            row(ui, tr("Blade thickness"), |ui| {
                value(ui, &mut t.blade_thickness, "m")
            });
            row(ui, tr("Shaft diameter"), |ui| {
                value(ui, &mut t.shaft_diameter, "m")
            });
        }
        row(ui, tr("Baffles"), |ui| some(ui, &mut t.baffles));
        if t.baffles > 0 {
            row(ui, tr("Baffle width"), |ui| {
                value(ui, &mut t.baffle_width, "m")
            });
            row(ui, tr("Baffle thickness"), |ui| {
                value(ui, &mut t.baffle_thickness, "m")
            });
        }
        row(ui, tr("Speed"), |ui| value(ui, &mut t.rpm, "rpm"));
        row(ui, tr("Density"), |ui| value(ui, &mut t.density, "kg/m³"));
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut t.viscosity, "m²/s")
        });
        row(ui, tr("Cells across"), |ui| count(ui, &mut t.cells));
        if !t.is_laminar() {
            row(ui, tr("Turbulence model"), |ui| {
                for (model, title) in [
                    (EddyModel::RealizableKEpsilon, tr("Realizable k-ε")),
                    (EddyModel::KOmegaSst, "k-ω SST"),
                ] {
                    ui.selectable_value(&mut t.model, model, title);
                }
            });
            row(ui, tr("First cell y+"), |ui| value(ui, &mut t.y_plus, ""));
        }
        let reynolds = t.reynolds();
        if reynolds.is_finite() {
            row(ui, tr("Reynolds number"), |ui| {
                ui.label(rounded(reynolds));
            });
        }
    });
    t.keep_proportions(&before);
    if t.whole.is_some() {
        ui.add_space(space::SM);
        let about = if t.is_pitched() {
            tr(
                "Blades on a shaft that comes in from above. Pitched above 0 degrees they push the liquid down, and below 0 up, whichever way they turn. Solving it takes some minutes.",
            )
        } else {
            tr(
                "A disc turbine under a shaft that comes in from above, with the usual proportions. Solving it takes some minutes.",
            )
        };
        ui.label(RichText::new(about).weak());
    }
    if t.moving.is_some() {
        ui.add_space(space::SM);
        ui.label(RichText::new(tr(
            "The blades go past the baffles step by step. It takes some minutes in a section, and a few for each turn in 3D.",
        )).weak());
    }
}

fn impeller_fields(ui: &mut Ui, w: &mut Impeller) {
    let before = w.clone();
    grid(ui, "new_impeller", |ui| {
        row(ui, tr("What is solved"), |ui| {
            ui.selectable_value(&mut w.whole, false, tr("A section, one cell high"));
            ui.selectable_value(&mut w.whole, true, tr("The whole wheel, in 3D"));
        });
        // In a casing no two passages have the same flow.
        let parts = if w.casing.is_some() { 1 } else { w.blades };
        only_a_part(ui, &mut w.passage, parts);
        row(ui, tr("Inlet diameter"), |ui| {
            value(ui, &mut w.inlet_diameter, "m")
        });
        row(ui, tr("Wheel diameter"), |ui| {
            value(ui, &mut w.outlet_diameter, "m")
        });
        row(ui, tr("Height at the inlet"), |ui| {
            value(ui, &mut w.inlet_height, "m")
        });
        row(ui, tr("Height at the outlet"), |ui| {
            value(ui, &mut w.outlet_height, "m")
        });
        row(ui, tr("Blades"), |ui| {
            ui.add(DragValue::new(&mut w.blades).speed(0.1).range(2..=100));
        });
        row(ui, tr("Blade thickness"), |ui| {
            value(ui, &mut w.blade_thickness, "m")
        });
        row(ui, tr("Blade angle at the inlet"), |ui| {
            value(ui, &mut w.inlet_angle, "°")
        });
        row(ui, tr("Blade angle at the outlet"), |ui| {
            value(ui, &mut w.outlet_angle, "°")
        });
        row(ui, tr("Speed"), |ui| value(ui, &mut w.rpm, "rpm"));
        row(ui, tr("Given at the inlet"), |ui| {
            let mut pressure = w.inlet_pressure.is_some();
            ui.selectable_value(&mut pressure, false, tr("Volume flow"));
            ui.selectable_value(&mut pressure, true, tr("Total pressure"));
            if pressure != w.inlet_pressure.is_some() {
                w.inlet_pressure = pressure.then_some(0.0);
            }
        });
        if let Some(pressure) = &mut w.inlet_pressure {
            row(ui, tr("Total pressure"), |ui| value(ui, pressure, "Pa"));
            row(ui, tr("Expected flow"), |ui| value(ui, &mut w.flow, "m³/s"));
        } else {
            row(ui, tr("Volume flow"), |ui| value(ui, &mut w.flow, "m³/s"));
        }
        row(ui, tr("Spiral casing"), |ui| {
            let mut casing = w.casing.is_some();
            ui.checkbox(&mut casing, "");
            w.set_casing(casing);
        });
        if let Some(casing) = &mut w.casing {
            row(ui, tr("Casing radius at the tongue"), |ui| {
                value(ui, &mut casing.start, "m")
            });
            row(ui, tr("Casing radius at its end"), |ui| {
                value(ui, &mut casing.end, "m")
            });
            row(ui, tr("Casing height at its end"), |ui| {
                value(ui, &mut casing.height, "m")
            });
            row(ui, tr("Duct length"), |ui| value(ui, &mut casing.duct, "m"));
        }
        row(ui, tr("Density"), |ui| value(ui, &mut w.density, "kg/m³"));
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut w.viscosity, "m²/s")
        });
        row(ui, tr("Cells across"), |ui| count(ui, &mut w.cells));
        row(ui, tr("Turbulence model"), |ui| {
            for (model, title) in [
                (EddyModel::KOmegaSst, "k-ω SST"),
                (EddyModel::RealizableKEpsilon, tr("Realizable k-ε")),
            ] {
                ui.selectable_value(&mut w.model, model, title);
            }
        });
        row(ui, tr("First cell y+"), |ui| value(ui, &mut w.y_plus, ""));
    });
    w.keep_fitting(&before);
    ui.add_space(space::SM);
    let note = |text| RichText::new(text).weak();
    ui.label(note(tr(
        "A blade's angle is the one it makes with the circle it crosses: under 90° it leans back, over 90° forward. A casing fits the flow until you change its numbers.",
    )));
    if w.whole && !w.passage {
        ui.label(note(tr("Solving the whole wheel takes some minutes.")));
    }
}

fn enclosure_fields(ui: &mut Ui, e: &mut Enclosure) {
    grid(ui, "new_enclosure", |ui| {
        if let EnclosureShape::Rectangle {
            width,
            height,
            cells_x,
            cells_y,
            ..
        } = &mut e.shape
        {
            row(ui, tr("Width"), |ui| value(ui, width, "m"));
            row(ui, tr("Height"), |ui| value(ui, height, "m"));
            row(ui, tr("Cells across"), |ui| count(ui, cells_x));
            row(ui, tr("Cells up"), |ui| count(ui, cells_y));
        }
        row(ui, tr("Hot wall"), |ui| value(ui, &mut e.hot, "K"));
        row(ui, tr("Cold wall"), |ui| value(ui, &mut e.cold, "K"));
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut e.viscosity, "m²/s")
        });
        row(ui, tr("Prandtl number"), |ui| value(ui, &mut e.prandtl, ""));
        if let Ok(rayleigh) = e.rayleigh()
            && rayleigh.is_finite()
        {
            row(ui, tr("Rayleigh number"), |ui| {
                ui.label(format!("{rayleigh:.2e}"));
            });
        }
    });
}

fn plate_fields(ui: &mut Ui, p: &mut Plate) {
    let mut turbulent = p.turbulent;
    if ui
        .checkbox(&mut turbulent, tr("Turbulent (k-ω SST, wall functions)"))
        .changed()
    {
        // The two plates have different sizes, so each starts from its own numbers.
        *p = if turbulent {
            Plate::turbulent()
        } else {
            Plate::default()
        };
    }
    grid(ui, "new_plate", |ui| {
        row(ui, tr("Plate length"), |ui| value(ui, &mut p.length, "m"));
        if !p.turbulent {
            row(ui, tr("Slip wall ahead"), |ui| {
                value(ui, &mut p.upstream, "m")
            });
        }
        row(ui, tr("Height"), |ui| value(ui, &mut p.height, "m"));
        row(ui, tr("Cells along the plate"), |ui| {
            count(ui, &mut p.cells_x)
        });
        if !p.turbulent {
            row(ui, tr("Cells ahead"), |ui| count(ui, &mut p.cells_up));
        }
        row(ui, tr("Cells across"), |ui| count(ui, &mut p.cells_y));
        row(ui, tr("Stream speed"), |ui| value(ui, &mut p.speed, "m/s"));
        row(ui, tr("Viscosity"), |ui| {
            value(ui, &mut p.viscosity, "m²/s")
        });
        if p.turbulent {
            row(ui, tr("Turbulence intensity"), |ui| {
                value(ui, &mut p.intensity, "")
            });
            row(ui, tr("Mixing length"), |ui| {
                value(ui, &mut p.length_scale, "m")
            });
        }
    });
}

fn jet_fields(ui: &mut Ui, j: &mut Jet) {
    grid(ui, "new_jet", |ui| {
        row(ui, tr("Orifice radius"), |ui| {
            value(ui, &mut j.orifice_radius, "mm")
        });
        row(ui, tr("Atmosphere length"), |ui| {
            value(ui, &mut j.length, "mm")
        });
        row(ui, tr("Atmosphere radius"), |ui| {
            value(ui, &mut j.radius, "mm")
        });
        row(ui, tr("Total pressure"), |ui| {
            value(ui, &mut j.total_pressure, "Pa")
        });
        row(ui, tr("Total temperature"), |ui| {
            value(ui, &mut j.total_temperature, "K")
        });
        row(ui, tr("Ambient pressure"), |ui| {
            value(ui, &mut j.ambient_pressure, "Pa")
        });
        row(ui, tr("Cells along the axis"), |ui| {
            count(ui, &mut j.cells_axial)
        });
        row(ui, tr("Cells across the orifice"), |ui| {
            count(ui, &mut j.cells_orifice)
        });
        row(ui, tr("Cells outside the orifice"), |ui| {
            count(ui, &mut j.cells_outer)
        });
    });
}

/// The choice of mesh: blocks, or triangles made by the engine's own mesher at a cell size.
fn mesh_rows(ui: &mut Ui, n: &mut Nozzle) {
    row(ui, tr("Mesh"), |ui| {
        let mut triangles = n.cell_size.is_some();
        if ui
            .checkbox(&mut triangles, tr("Triangles (unstructured)"))
            .changed()
        {
            n.cell_size = triangles.then(|| (n.throat_diameter / 10.0).max(0.5));
        }
    });
    if let Some(size) = n.cell_size.as_mut() {
        row(ui, tr("Cell size"), |ui| value(ui, size, "mm"));
    }
}

fn nozzle_fields(ui: &mut Ui, n: &mut Nozzle) {
    grid(ui, "new_nozzle", |ui| {
        row(ui, tr("Inlet diameter"), |ui| {
            value(ui, &mut n.inlet_diameter, "mm")
        });
        row(ui, tr("Throat diameter"), |ui| {
            value(ui, &mut n.throat_diameter, "mm")
        });
        row(ui, tr("Outlet diameter"), |ui| {
            value(ui, &mut n.outlet_diameter, "mm")
        });
        row(ui, tr("Converging length"), |ui| {
            value(ui, &mut n.converging_length, "mm")
        });
        row(ui, tr("Diverging length"), |ui| {
            value(ui, &mut n.diverging_length, "mm")
        });
        row(ui, tr("Inlet speed"), |ui| {
            value(ui, &mut n.inlet_speed, "m/s")
        });
        row(ui, tr("Inlet temperature"), |ui| {
            value(ui, &mut n.inlet_temperature, "K")
        });
        row(ui, tr("Outlet pressure"), |ui| {
            value(ui, &mut n.outlet_pressure, "Pa")
        });
        row(ui, tr("Cells across"), |ui| count(ui, &mut n.radial_cells));
        mesh_rows(ui, n);
        if n.kind == vortia_cases::NozzleKind::Planar {
            row(ui, tr("Half section"), |ui| {
                ui.checkbox(&mut n.half, tr("Symmetry plane on the axis"));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_number_is_written_with_an_exponent_and_never_as_nothing() {
        assert_eq!(tiny(8.58e-7).as_deref(), Some("8.58e-7"));
        assert_eq!(tiny(-1.5e-5).as_deref(), Some("-1.5e-5"));
        assert_eq!(tiny(1.0 / 3e6).as_deref(), Some("3.33333e-7"));
        assert_eq!(tiny(0.0), None);
        assert_eq!(tiny(0.02), None);
        assert_eq!(tiny(f64::NAN), None);
    }

    #[test]
    fn the_grid_keeps_its_step_while_it_is_legible_and_grows_as_the_drawing_shrinks() {
        assert_eq!(grid_step(5.0, 4.0), 5.0);
        assert_eq!(grid_step(5.0, 2.0), 5.0);
        // 5 mm at 1.6 points a millimetre is 8 points: one step up, to 10 mm.
        assert_eq!(grid_step(5.0, 1.6), 10.0);
        let far = grid_step(5.0, 0.01);
        assert!(far * 0.01 >= 10.0 && far.is_finite());
        // A nonsense grid terminates and stays finite.
        assert!(grid_step(0.0, 1.0).is_finite());
        assert!(grid_step(f64::NAN, 1.0).is_nan() || grid_step(f64::NAN, 1.0).is_finite());
    }

    #[test]
    fn the_gallery_lists_every_kind_once() {
        let listed: Vec<Kind> = Kind::GROUPS
            .iter()
            .flat_map(|(_, kinds)| kinds.iter().copied())
            .collect();
        assert_eq!(listed.len(), Kind::ALL.len());
        for kind in Kind::ALL {
            assert_eq!(listed.iter().filter(|k| **k == kind).count(), 1, "{kind:?}");
            assert!(!kind.tagline().is_empty());
        }
    }

    #[test]
    fn a_kind_named_on_the_command_line_opens_and_a_stranger_leaves_the_gallery() {
        let base = tempfile::tempdir().unwrap();
        let mut form = NewCase::new(base.path());
        assert!(form.in_gallery());
        assert!(!form.choose_named("nonsense"));
        assert!(form.in_gallery());
        assert!(form.choose_named("region"));
        assert!(form.in_studio() && !form.in_gallery());
        assert!(form.choose_named("channel"));
        assert!(!form.in_studio() && !form.in_gallery());
        form.leave();
        assert!(form.in_gallery());
    }

    #[test]
    fn every_kind_makes_a_case_the_app_opens() {
        for kind in Kind::ALL {
            let base = tempfile::tempdir().unwrap();
            let mut form = NewCase::new(base.path());
            form.choose(kind);
            form.propose(base.path());
            if kind == Kind::Imported {
                // The one kind that needs a file: a circle drawn in millimetres.
                let file = base.path().join("circle.dxf");
                std::fs::write(&file, crate::app::imported::CIRCLE_DXF).unwrap();
                form.imported.file = file.display().to_string();
                form.imported.load_now();
                form.propose(base.path());
            }
            if kind == Kind::Modelled {
                // A part built, and a mesh as coarse as the form allows.
                form.modelled.prepare_for_test();
                form.propose(base.path());
            }
            if kind == Kind::Inside {
                form.inside.prepare_for_test(base.path());
                form.propose(base.path());
            }
            let dir = form.create_now().unwrap();
            assert!(dir.starts_with(base.path()));
            assert!(dir.join("system/controlDict").is_file(), "{kind:?}");
            assert!(dir.join("constant/polyMesh/points").is_file(), "{kind:?}");
        }
    }

    #[test]
    fn a_case_is_made_away_from_the_window_and_told_once() {
        let base = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let mut form = NewCase::new(base.path());
        form.create(&ctx).unwrap();
        assert!(form.making.is_working(), "the button's frame does not wait");
        // Asked again meanwhile, it is not made twice.
        form.create(&ctx).unwrap();
        let made = loop {
            if let Some(made) = form.made() {
                break made;
            }
            std::thread::yield_now();
        };
        assert!(made.unwrap().join("system/controlDict").is_file());
        assert!(form.made().is_none());
        // The folder is taken now: the refusal arrives the same way.
        form.create(&ctx).unwrap();
        let refused = loop {
            if let Some(made) = form.made() {
                break made;
            }
            std::thread::yield_now();
        };
        assert!(refused.is_err());
    }

    #[test]
    fn a_sketched_case_keeps_its_sketch_and_follows_its_dimensions() {
        let base = tempfile::tempdir().unwrap();
        let mut form = NewCase::new(base.path());
        form.choose(Kind::Sketch);
        form.propose(base.path());
        let height = form
            .region
            .dimensions()
            .into_iter()
            .find(|d| d.label.starts_with("Height") && d.value > 55.0)
            .unwrap();
        form.region.set_dimension(height.index, 80.0).unwrap();
        let dir = form.create_now().unwrap();
        let kept = dir.join("sketch.vortia-sketch");
        assert!(kept.is_file());
        assert_eq!(
            &vortia_sketch::Sketch::open(&kept).unwrap(),
            form.region.sketch()
        );
        // A wall the mesher cannot read stops the case before anything is written.
        let mut broken = NewCase::new(base.path());
        broken.choose(Kind::Sketch);
        broken.propose(base.path());
        broken.segments = 1;
        let folder = broken.folder.clone();
        assert!(broken.create_now().is_err());
        assert!(!Path::new(&folder).exists());
    }

    #[test]
    fn a_drawn_region_keeps_its_sketch_and_needs_an_inlet_and_an_outlet() {
        let base = tempfile::tempdir().unwrap();
        let mut form = NewCase::new(base.path());
        form.choose(Kind::Region);
        form.propose(base.path());
        form.drawn.cell_size = 10.0;
        let (outlet, _) = form
            .region
            .names()
            .into_iter()
            .find(|(_, n)| n == "outlet")
            .unwrap();
        // Without an outlet nothing is written.
        form.region.rename(outlet, "wall").unwrap();
        let folder = form.folder.clone();
        assert!(form.create_now().unwrap_err().contains("outlet"));
        assert!(!Path::new(&folder).exists());
        form.region.rename(outlet, "outlet").unwrap();
        let dir = form.create_now().unwrap();
        assert!(dir.join("0/U").is_file());
        let kept = dir.join("sketch.vortia-sketch");
        assert_eq!(
            &vortia_sketch::Sketch::open(&kept).unwrap(),
            form.region.sketch()
        );
        let boundary = std::fs::read_to_string(dir.join("constant/polyMesh/boundary")).unwrap();
        assert!(boundary.contains("block") && boundary.contains("inlet"));
    }

    #[test]
    fn a_drawn_region_is_written_for_the_physics_chosen() {
        for (physics, application) in [
            (vortia_cases::Physics::Laminar, "simpleFoam"),
            (vortia_cases::Physics::Rans, "simpleFoam"),
            (vortia_cases::Physics::Potential, "potentialFoam"),
        ] {
            let base = tempfile::tempdir().unwrap();
            let mut form = NewCase::new(base.path());
            form.choose(Kind::Region);
            form.propose(base.path());
            form.drawn.cell_size = 10.0;
            form.drawn.physics = physics;
            let dir = form.create_now().unwrap();
            let control = std::fs::read_to_string(dir.join("system/controlDict")).unwrap();
            assert!(control.contains(application), "{physics:?}: {control}");
            assert_eq!(
                dir.join("0/k").is_file(),
                physics == vortia_cases::Physics::Rans
            );
        }
    }

    #[test]
    fn the_folder_proposed_is_never_one_that_exists() {
        let base = tempfile::tempdir().unwrap();
        let mut form = NewCase::new(base.path());
        assert!(form.folder.ends_with("channel"));
        let first = form.create_now().unwrap();
        form.propose(base.path());
        assert_ne!(PathBuf::from(&form.folder), first);
        assert!(form.folder.ends_with("channel-2"));
        // Creating over a case that is there is refused and leaves it alone.
        form.folder = first.display().to_string();
        let err = form.create_now().unwrap_err();
        assert!(err.contains("not empty"), "{err}");
        assert!(first.join("system/controlDict").is_file());
    }

    #[test]
    fn nothing_is_made_without_a_folder_or_with_numbers_that_cannot_work() {
        let base = tempfile::tempdir().unwrap();
        let mut form = NewCase::new(base.path());
        form.folder = "  ".into();
        assert!(form.create_now().is_err());
        form.propose(base.path());
        form.channel.length = -1.0;
        let err = form.create_now().unwrap_err();
        assert!(err.contains("length"), "{err}");
        assert!(!Path::new(form.folder.trim()).exists());
    }

    #[test]
    fn triangles_can_be_chosen_for_a_nozzle_and_for_a_sketch() {
        for kind in [Kind::PlanarNozzle, Kind::AxisymmetricNozzle, Kind::Sketch] {
            let base = tempfile::tempdir().unwrap();
            let mut form = NewCase::new(base.path());
            form.choose(kind);
            form.planar.cell_size = Some(8.0);
            form.wedge.cell_size = Some(8.0);
            form.sketched.cell_size = Some(8.0);
            form.propose(base.path());
            let dir = form.create_now().unwrap();
            // The mesh came from the unstructured mesher, not from a blockMeshDict.
            assert!(!dir.join("system/blockMeshDict").exists(), "{kind:?}");
            assert!(dir.join("constant/polyMesh/points").exists(), "{kind:?}");
        }
    }

    #[test]
    fn a_reynolds_number_is_written_out_with_three_digits() {
        for (v, text) in [
            (99.704, "99.7"),
            (7.0, "7.00"),
            (299.4, "299"),
            (23_004.0, "23000"),
            (0.5, "5.00e-1"),
            (2.0e6, "2.00e6"),
        ] {
            assert_eq!(rounded(v), text);
        }
    }
}
