//! A Fluent case as a case this engine runs: the mesh of a `.cas.h5`, the conditions its zones
//! set and, when its `.dat.h5` is given, the saved solution as the start.
//!
//! Only what the compressible solver does is taken: an axisymmetric, steady, density-based case
//! of one ideal gas with constant properties, inviscid or with Spalart-Allmaras, bounded by
//! pressure inlets, pressure outlets, walls and the axis. Anything else is refused with the
//! reason, never approximated.

use std::fmt::Write as _;
use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::RawPolyMesh;
use vortia_mesh::cff::{self, SavedFields};
use vortia_mesh::fluent_setup::{self, Setup, Viscous, Zone};

use crate::files::{self, File, header};
use crate::revolved::{area_ratio, mach_of_pressure, outlet_behind_shock};
use crate::{CaseError, Created, MAX_CELLS, Result};

/// J/(kmol K).
const UNIVERSAL_GAS: f64 = 8314.462618;

/// How to make the case.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluentOptions {
    /// The angle of the wedge the plane mesh is turned into, in degrees.
    pub wedge_angle: f64,
    /// How many iterations the case is set to run.
    pub iterations: usize,
    pub turbulence: FluentTurbulence,
    pub order: SpaceOrder,
    /// What the walls do with heat, `None` as the Fluent case says.
    pub wall_temperature: Option<WallHeat>,
}

/// How the flow is carried from the cells to their faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpaceOrder {
    /// Upwind: each face takes its cell's value. It smears waves over several cells; it is here to
    /// be compared with a solution somebody else got with it.
    First,
    /// Limited slopes in the cells.
    #[default]
    Second,
}

impl SpaceOrder {
    /// The names `vortia new fluent` takes.
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "first" => Some(Self::First),
            "second" => Some(Self::Second),
            _ => None,
        }
    }

    fn scheme(self) -> &'static str {
        match self {
            Self::First => "upwind",
            Self::Second => "Minmod",
        }
    }

    /// Without slopes the central flux also smears the layers the gas slides along, so the first
    /// order goes with the one that keeps them.
    fn flux(self) -> &'static str {
        match self {
            Self::First => "HLLC",
            Self::Second => "Kurganov",
        }
    }
}

/// What every wall of a viscous case does with heat, whatever the Fluent case says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WallHeat {
    Adiabatic,
    /// Held at this temperature, K.
    Held(f64),
}

impl WallHeat {
    /// `adiabatic` or a temperature in K, above 0 and below 10 000.
    pub fn from_word(word: &str) -> Option<Self> {
        if word == "adiabatic" {
            return Some(Self::Adiabatic);
        }
        let t = word.parse::<f64>().ok()?;
        (t > 0.0 && t < 10_000.0).then_some(Self::Held(t))
    }
}

/// The turbulence model of the case made from a Fluent case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FluentTurbulence {
    /// The Fluent case's own.
    #[default]
    AsInFluent,
    KOmegaSst,
    /// k-omega SST with Suzen and Hoffmann's correction for fast free jets.
    KOmegaSstCompressible,
}

impl FluentTurbulence {
    /// The names `vortia new fluent` takes.
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "fluent" => Some(Self::AsInFluent),
            "kOmegaSST" => Some(Self::KOmegaSst),
            "kOmegaSST-SuzenHoffmann" => Some(Self::KOmegaSstCompressible),
            _ => None,
        }
    }
}

impl Default for FluentOptions {
    fn default() -> Self {
        Self {
            wedge_angle: 5.0,
            iterations: 20_000,
            turbulence: FluentTurbulence::AsInFluent,
            order: SpaceOrder::Second,
            wall_temperature: None,
        }
    }
}

/// What a boundary of the Fluent case became.
#[derive(Debug, Clone, PartialEq)]
pub struct FluentBoundary {
    pub patch: String,
    /// The Fluent zone type.
    pub kind: String,
    /// What the case does there, in words.
    pub condition: String,
}

/// What [`create_from_fluent`] made.
#[derive(Debug, Clone, PartialEq)]
pub struct FluentCase {
    pub created: Created,
    pub viscous: Viscous,
    /// Whether the start is the solution saved in the data file (`false`: the inlet's gas
    /// expanded towards the rest of the domain, which is at rest).
    pub from_saved_solution: bool,
    /// Ratio of specific heats of the gas.
    pub gamma: f64,
    pub boundaries: Vec<FluentBoundary>,
}

/// The saved solution, cell by cell, in the mesh's order. Pressures are absolute.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Start {
    pub p: Vec<f64>,
    pub t: Vec<f64>,
    pub axial: Vec<f64>,
    pub radial: Vec<f64>,
    pub nu_tilda: Option<Vec<f64>>,
    /// Whether it is a solution to hold on to, and not an estimate the run replaces.
    pub saved: bool,
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(CaseError::Invalid(message.into()))
}

/// Makes in `dir` the case `case` describes, starting from the solution in `data` when given.
pub fn create_from_fluent(
    dir: &Path,
    case: &Path,
    data: Option<&Path>,
    options: &FluentOptions,
) -> Result<FluentCase> {
    if dir.exists() && !files::is_empty_dir(dir) {
        return invalid(format!(
            "'{}' already exists and is not empty",
            dir.display()
        ));
    }
    if !(options.wedge_angle.is_finite() && (0.1..=10.0).contains(&options.wedge_angle)) {
        return invalid(format!(
            "the wedge angle must be between 0.1 and 10 degrees, not {}",
            options.wedge_angle
        ));
    }
    let mesh_error = |e: vortia_mesh::MeshError| CaseError::Mesh(e.to_string());
    let setup = fluent_setup::read(case).map_err(mesh_error)?;
    supported(&setup, options.turbulence)?;
    let plane =
        cff::cff_to_foam(case, vortia_mesh::fluent::Options::default()).map_err(mesh_error)?;
    let cells = cell_count(&plane);
    let mesh = vortia_mesh::wedge::to_wedge(&plane, options.wedge_angle).map_err(mesh_error)?;
    let start = match data {
        None => None,
        Some(_) if options.turbulence != FluentTurbulence::AsInFluent => {
            return invalid(
                "the saved solution is not read for k-omega SST yet: leave the data file out",
            );
        }
        Some(data) => {
            let saved = SavedFields::inspect(data).map_err(mesh_error)?;
            if !saved.matches(case) {
                return invalid(format!(
                    "'{}' is the data of the case '{}', which is not '{}' beside it",
                    data.display(),
                    saved.case_name,
                    case.display()
                ));
            }
            let field = |name: &str| {
                saved.scalar(case, name, cells).map_err(|e| {
                    CaseError::Invalid(format!("the data file has no usable {name}: {e}"))
                })
            };
            let gauge = field("SV_P")?;
            Some(Start {
                p: gauge.iter().map(|p| p + setup.operating_pressure).collect(),
                t: field("SV_T")?,
                axial: field("SV_U")?,
                radial: field("SV_V")?,
                nu_tilda: match setup.viscous {
                    Viscous::SpalartAllmaras => Some(field("SV_NUT")?),
                    _ => None,
                },
                saved: true,
            })
        }
    };
    write(dir, &setup, mesh, start.as_ref(), options)
}

fn cell_count(mesh: &RawPolyMesh) -> usize {
    mesh.owner
        .iter()
        .chain(&mesh.neighbour)
        .max()
        .map_or(0, |i| i.saturating_add(1))
}

/// Refuses what the compressible solver would not solve as the Fluent case states it.
fn supported(setup: &Setup, turbulence: FluentTurbulence) -> Result<()> {
    if setup.three_dimensional || !setup.axisymmetric {
        return invalid(
            "only axisymmetric Fluent cases are made into a case for now: this one is planar or 3D",
        );
    }
    if !setup.energy {
        return invalid(
            "the Fluent case does not solve the energy equation: it is not a compressible case",
        );
    }
    if !setup.steady {
        return invalid(
            "the Fluent case is transient: only steady cases are made into a case for now",
        );
    }
    match setup.viscous {
        Viscous::SpalartAllmaras | Viscous::OtherTurbulence
            if turbulence != FluentTurbulence::AsInFluent => {}
        Viscous::Inviscid | Viscous::Laminar if turbulence != FluentTurbulence::AsInFluent => {
            return invalid(
                "the Fluent case has no turbulence model: it is not made into a k-omega SST case",
            );
        }
        Viscous::Inviscid | Viscous::SpalartAllmaras => {}
        Viscous::Laminar => {
            return invalid(
                "the Fluent case is laminar: only inviscid and Spalart-Allmaras cases are made into a case for now",
            );
        }
        Viscous::OtherTurbulence => {
            return invalid(
                "the Fluent case uses a turbulence model other than Spalart-Allmaras, whose name is not read: if it is k-omega SST, add turbulence=kOmegaSST",
            );
        }
    }
    Ok(())
}

/// The gas as the solver needs it.
struct Gas {
    mol_weight: f64,
    cp: f64,
    gamma: f64,
    /// J/(kg K).
    r: f64,
    /// 0 for an inviscid case.
    mu: f64,
    prandtl: f64,
}

fn gas(setup: &Setup) -> Result<Gas> {
    let Some(g) = &setup.gas else {
        return invalid("the Fluent case names no material for its fluid zone");
    };
    if !g.ideal_gas {
        return invalid(format!(
            "the density of '{}' is not the ideal-gas law: the compressible solver needs an ideal gas",
            g.name
        ));
    }
    let positive = |v: Option<f64>, what: &str| match v {
        Some(v) if v.is_finite() && v > 0.0 => Ok(v),
        _ => invalid(format!(
            "'{}' has no constant {what}: only constant properties are taken",
            g.name
        )),
    };
    let mol_weight = positive(g.mol_weight, "molecular weight")?;
    let cp = positive(g.cp, "specific heat")?;
    let r = UNIVERSAL_GAS / mol_weight;
    if cp <= r * 1.01 {
        return invalid(format!(
            "a specific heat of {cp} J/(kg K) is not above the gas constant {r} J/(kg K) of '{}'",
            g.name
        ));
    }
    let (mu, prandtl) = if setup.viscous == Viscous::Inviscid {
        (0.0, 1.0)
    } else {
        let mu = positive(g.viscosity, "viscosity")?;
        let k = positive(g.conductivity, "thermal conductivity")?;
        (mu, mu * cp / k)
    };
    Ok(Gas {
        mol_weight,
        cp,
        gamma: cp / (cp - r),
        r,
        mu,
        prandtl,
    })
}

/// What a patch does.
#[derive(Debug, Clone, PartialEq)]
enum Role {
    /// The inlet that drives the flow: its total pressure and temperature.
    Inlet {
        p0: f64,
        t0: f64,
        ratio: f64,
        intensity: f64,
    },
    /// A pressure inlet below the driving one: still gas at its total state, which the flow may
    /// enter from or leave to.
    Reservoir {
        p0: f64,
        t0: f64,
        ratio: f64,
        intensity: f64,
    },
    /// A pressure outlet: its static pressure, and its total temperature for what comes back.
    Outlet {
        p: f64,
        t0: f64,
        ratio: f64,
        intensity: f64,
    },
    /// A wall, held at a temperature (K) or taking no heat.
    Wall { temperature: Option<f64> },
}

/// What the wall of a viscous case is held at, `None` when it takes no heat. Refuses what this case
/// would not do as Fluent's: a wall that is not still, smooth and without slip, or one whose heat the person has to state.
fn wall_temperature(zone: &Zone, setup: &Setup, asked: Option<WallHeat>) -> Result<Option<f64>> {
    // A gas without friction does not conduct heat either: nothing of the wall is felt.
    if setup.viscous == Viscous::Inviscid {
        if asked.is_some() {
            return invalid(
                "the Fluent case is inviscid: its gas does not conduct heat, so leave wall-temperature out",
            );
        }
        return Ok(None);
    }
    let wall = zone.wall.unwrap_or_default();
    let name = &zone.name;
    if wall.moving {
        return invalid(format!(
            "the wall '{name}' moves in the Fluent case: only still walls are taken"
        ));
    }
    if wall.shear.unwrap_or(0) != 0 {
        return invalid(format!(
            "the wall '{name}' is not a no-slip wall in the Fluent case (shear-bc is not 0): only no-slip walls are taken"
        ));
    }
    if wall.rough.unwrap_or(0) != 0 {
        return invalid(format!(
            "the wall '{name}' is rough in the Fluent case (rough-bc is not 0): only smooth walls are taken"
        ));
    }
    match (asked, wall.thermal.unwrap_or(1), wall.heat_flux) {
        (Some(WallHeat::Held(t)), _, _) => Ok(Some(t)),
        (Some(WallHeat::Adiabatic), _, _) => Ok(None),
        (None, 1, Some(0.0)) => Ok(None),
        // A case that says nothing of its wall has the one Fluent starts with.
        (None, 1, None) if wall.thermal.is_none() => Ok(None),
        _ => invalid(format!(
            "the wall '{name}' exchanges heat in the Fluent case, in a way this program does not read: add wall-temperature=K to hold it at a temperature, or wall-temperature=adiabatic to leave the heat out"
        )),
    }
}

fn finite(v: Option<f64>, zone: &Zone, what: &str) -> Result<f64> {
    match v {
        Some(v) if v.is_finite() => Ok(v),
        _ => invalid(format!(
            "the {} '{}' has no constant {what}: profiles and expressions are not taken",
            zone.kind, zone.name
        )),
    }
}

fn above_zero(v: f64, zone: &Zone, what: &str) -> Result<f64> {
    if v > 0.0 {
        Ok(v)
    } else {
        invalid(format!(
            "the {what} of the {} '{}' is {v}, which is not above zero (with the operating pressure added)",
            zone.kind, zone.name
        ))
    }
}

/// The role of each patch of `mesh` that is neither a wedge side nor empty, in the mesh's order.
fn roles(
    setup: &Setup,
    mesh: &RawPolyMesh,
    options: &FluentOptions,
) -> Result<Vec<(String, String, Role)>> {
    let op = setup.operating_pressure;
    let ratio = |zone: &Zone| match zone.viscosity_ratio {
        Some(r) if r.is_finite() && r > 0.0 => r,
        _ => 1.0,
    };
    // Fluent's own default is 5 %.
    let intensity = |zone: &Zone| match zone.turbulent_intensity {
        Some(i) if i.is_finite() && (0.0..=1.0).contains(&i) => i,
        _ => 0.05,
    };
    let mut found = Vec::new();
    for patch in &mesh.patches {
        if matches!(patch.kind.as_str(), "wedge" | "empty") || patch.n_faces == 0 {
            continue;
        }
        let name = &patch.name;
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return invalid(format!("the boundary name '{name}' cannot name a patch"));
        }
        let Some(zone) = setup.zones.iter().find(|z| &z.name == name) else {
            return invalid(format!(
                "the mesh has a boundary '{name}' that the case's settings do not describe"
            ));
        };
        let role = match zone.kind.as_str() {
            "wall" => Role::Wall {
                temperature: wall_temperature(zone, setup, options.wall_temperature)?,
            },
            "pressure-inlet" => Role::Inlet {
                p0: above_zero(
                    finite(zone.total_pressure, zone, "total pressure")? + op,
                    zone,
                    "total pressure",
                )?,
                t0: above_zero(
                    finite(zone.total_temperature, zone, "total temperature")?,
                    zone,
                    "total temperature",
                )?,
                ratio: ratio(zone),
                intensity: intensity(zone),
            },
            "pressure-outlet" => Role::Outlet {
                p: above_zero(
                    finite(zone.pressure, zone, "pressure")? + op,
                    zone,
                    "pressure",
                )?,
                t0: above_zero(
                    finite(zone.total_temperature, zone, "backflow total temperature")?,
                    zone,
                    "backflow total temperature",
                )?,
                ratio: ratio(zone),
                intensity: intensity(zone),
            },
            other => {
                return invalid(format!(
                    "the boundary '{name}' is a {other}, a type that is not made into a condition yet (pressure-inlet, pressure-outlet, wall and axis are)"
                ));
            }
        };
        found.push((name.clone(), zone.kind.clone(), role));
    }
    // The pressure inlet with the highest total pressure drives the flow; the others are still
    // gas around it.
    let highest = found
        .iter()
        .filter_map(|(_, _, r)| match r {
            Role::Inlet { p0, .. } => Some(*p0),
            _ => None,
        })
        .fold(f64::NEG_INFINITY, f64::max);
    if !highest.is_finite() {
        return invalid("the Fluent case has no pressure inlet: nothing drives the flow");
    }
    for (_, _, role) in &mut found {
        if let Role::Inlet {
            p0,
            t0,
            ratio,
            intensity,
        } = *role
            && p0 < highest
        {
            *role = Role::Reservoir {
                p0,
                t0,
                ratio,
                intensity,
            };
        }
    }
    Ok(found)
}

fn total_pressure(p0: f64, gamma: f64) -> String {
    format!(
        "type            totalPressure;\np0              uniform {p0:?};\nU               U;\nphi             phi;\nrho             rho;\npsi             thermo:psi;\ngamma           {gamma:?};\nvalue           uniform {p0:?};"
    )
}

fn total_temperature(kind: &str, t0: f64, gamma: f64) -> String {
    format!(
        "type            {kind};\nT0              uniform {t0:?};\nU               U;\nphi             phi;\npsi             thermo:psi;\ngamma           {gamma:?};\nvalue           uniform {t0:?};"
    )
}

/// The velocity on the edge of still gas at `t0` and `p`: it comes in as from a reservoir and
/// leaves only as fast as the pressure outside allows, whatever the temperature inside. The text is the one `vortia-solvers`
/// knows.
fn far_field_velocity(t0: f64, p: f64, gamma: f64, r: f64) -> String {
    pressure_velocity("farFieldPressureVelocity", "", (t0, p), (gamma, r))
}

/// The velocity on an outlet to gas at `t0` and `p`, the pair of `shockAwarePressureOutlet`: as the
/// far field's, except where a supersonic flow holds the pressure outside back.
pub(crate) fn outlet_velocity(t0: f64, p: f64, gamma: f64, r: f64) -> String {
    pressure_velocity(
        "shockAwareOutletVelocity",
        "  const scalar m2 = sqr(un/c);\n  if (un > 0 && m2 >= 1 && pi[i]*(1+2*gamma/(gamma+1)*(m2-1)) >= pFar) { continue; }\n",
        (t0, p),
        (gamma, r),
    )
}

fn pressure_velocity(
    name: &str,
    keeps: &str,
    (t0, p): (f64, f64),
    (gamma, r): (f64, f64),
) -> String {
    format!(
        "type            codedFixedValue;\nvalue           uniform (0 0 0);\nname            {name};\ncode\n#{{\n const scalar gamma = {gamma:?}, gasR = {r:?}, totalT = {t0:?}, pFar = {p:?};\n const auto& T = patch().lookupPatchField<volScalarField>(\"T\");\n const auto& p = patch().lookupPatchField<volScalarField>(\"p\");\n const scalarField ti(T.patchInternalField());\n const scalarField pi(p.patchInternalField());\n const vectorField ui(this->patchInternalField());\n const vectorField n(patch().nf());\n vectorField ub(ui);\n const scalar cstar = sqrt(2*gamma*gasR*totalT/(gamma+1));\n const scalar cp = gamma*gasR/(gamma-1);\n forAll(ub,i) {{\n  const scalar c = sqrt(gamma*gasR*max(ti[i],scalar(1)));\n  const scalar z = max(pi[i],scalar(1e-12))/(gasR*max(ti[i],scalar(1)))*c;\n  const scalar un = ui[i]&n[i];\n{keeps}  const scalar out = un+min(c,max(-2*c,(pi[i]-pFar)/z));\n  if (out > 0) {{ ub[i] = ui[i]+n[i]*(out-un); continue; }}\n  scalar lo = 0, hi = cstar;\n  for (int k=0; k<60; ++k) {{\n   const scalar q = 0.5*(lo+hi);\n   const scalar pb = pFar*pow(1-sqr(q)/(2*cp*totalT),gamma/(gamma-1));\n   if (pb > pi[i]+z*(un+q)) {{ lo = q; }} else {{ hi = q; }}\n  }}\n  ub[i] = -n[i]*0.5*(lo+hi);\n }}\n operator==(ub);\n#}};"
    )
}

/// What comes in carries `chi_mu / rho`, `chi_mu` being the zone's viscosity ratio times the
/// laminar viscosity; the text is the one `vortia-solvers` knows.
fn viscosity_ratio(chi_mu: f64, initial: f64) -> String {
    format!(
        "type            codedMixed;\nname            viscosityRatioNuTilda;\nrefValue        uniform {initial:?};\nrefGradient     uniform 0;\nvalueFraction   uniform 1;\nvalue           uniform {initial:?};\ncode\n#{{\n const auto& u = patch().lookupPatchField<volVectorField>(\"U\");\n const auto& rho = patch().lookupPatchField<volScalarField>(\"rho\");\n const vectorField n(patch().nf());\n this->refGrad() = 0;\n forAll(this->valueFraction(),i)\n {{\n  this->refValue()[i] = {chi_mu:?}/max(rho[i],scalar(1e-12));\n  this->valueFraction()[i] = ((u[i]&n[i]) <= 0) ? 1 : 0;\n }}\n#}};"
    )
}

/// How many times the share of the inlet state is averaged over the neighbours of each cell.
/// The share of the driving inlet below which a cell starts as gas at rest: the gas of the
/// inlet reaches as far as its share does.
const INLET_GAS_SHARE: f64 = 0.02;
const SHARE_TOLERANCE: f64 = 1.0e-10;
const SHARE_ITERATIONS: usize = 20_000;

/// The inlet's share of each cell and the way its gas goes there.
struct Reach {
    /// From 1 beside the driving inlet to 0 beside every other open boundary: the solution of
    /// Laplace's equation, which falls where the passage is narrow.
    share: Vec<f64>,
    /// The unit vector down the share, zero where it does not change.
    away: Vec<Vec3>,
}

/// Solves Laplace's equation for the inlet's share with conjugate gradients, the cells beside
/// the open boundaries held at 1 (driving inlet) and 0 (the others).
fn reach(mesh: &RawPolyMesh, roles: &[(String, String, Role)], cells: usize) -> Reach {
    let mut share = vec![0.0_f64; cells];
    let mut fixed = vec![false; cells];
    for patch in &mesh.patches {
        let Some((_, _, role)) = roles.iter().find(|(n, _, _)| n == &patch.name) else {
            continue;
        };
        let value = match role {
            Role::Inlet { .. } => 1.0,
            Role::Reservoir { .. } | Role::Outlet { .. } => 0.0,
            Role::Wall { .. } => continue,
        };
        let owners = mesh.owner.iter().skip(patch.start_face).take(patch.n_faces);
        for &cell in owners {
            if let (Some(s), Some(f)) = (share.get_mut(cell), fixed.get_mut(cell)) {
                *s = value;
                *f = true;
            }
        }
    }
    let centres = crate::revolved::cell_centres(mesh);
    let centre = |c: usize| centres.get(c).copied().unwrap_or_default();
    // Each face between two cells: the cells, the vector between their middles and the
    // face's area over that distance.
    let links: Vec<(usize, usize, Vec3, f64)> = mesh
        .owner
        .iter()
        .zip(&mesh.neighbour)
        .enumerate()
        .filter_map(|(f, (&a, &b))| {
            let points: Vec<Vec3> = mesh
                .faces
                .face(f)
                .iter()
                .filter_map(|&i| mesh.points.get(i).copied())
                .collect();
            let area = vortia_mesh::geometry::face_centre_and_area(&points)
                .1
                .norm();
            let d = centre(b) - centre(a);
            let length = d.norm();
            (a < cells && b < cells && area > 0.0 && length > 0.0).then_some((
                a,
                b,
                d,
                area / length,
            ))
        })
        .collect();
    let is_fixed = |c: usize| fixed.get(c).copied().unwrap_or(true);
    // The matrix on the cells that are not held, applied to `x` (zero on the held ones).
    let apply = |x: &[f64], out: &mut [f64]| {
        out.fill(0.0);
        for &(a, b, _, w) in &links {
            let (xa, xb) = (
                x.get(a).copied().unwrap_or(0.0),
                x.get(b).copied().unwrap_or(0.0),
            );
            if let Some(o) = out.get_mut(a).filter(|_| !is_fixed(a)) {
                *o += w * (xa - xb);
            }
            if let Some(o) = out.get_mut(b).filter(|_| !is_fixed(b)) {
                *o += w * (xb - xa);
            }
        }
    };
    let mut diagonal = vec![0.0_f64; cells];
    let mut residual = vec![0.0_f64; cells];
    for &(a, b, _, w) in &links {
        for (cell, other) in [(a, b), (b, a)] {
            if is_fixed(cell) {
                continue;
            }
            if let Some(d) = diagonal.get_mut(cell) {
                *d += w;
            }
            if let (Some(r), Some(s)) = (residual.get_mut(cell), share.get(other)) {
                *r += w * s;
            }
        }
    }
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let conditioned = |r: &[f64]| -> Vec<f64> {
        r.iter()
            .zip(&diagonal)
            .map(|(r, d)| if *d > 0.0 { r / d } else { 0.0 })
            .collect()
    };
    let mut x = vec![0.0_f64; cells];
    let mut z = conditioned(&residual);
    let mut direction = z.clone();
    let mut rz = dot(&residual, &z);
    let stop = SHARE_TOLERANCE * SHARE_TOLERANCE * rz;
    let mut product = vec![0.0_f64; cells];
    for _ in 0..SHARE_ITERATIONS {
        if rz <= stop || rz <= 0.0 {
            break;
        }
        apply(&direction, &mut product);
        let curvature = dot(&direction, &product);
        if curvature <= 0.0 {
            break;
        }
        let step = rz / curvature;
        for ((x, r), (d, q)) in x
            .iter_mut()
            .zip(&mut residual)
            .zip(direction.iter().zip(&product))
        {
            *x += step * d;
            *r -= step * q;
        }
        z = conditioned(&residual);
        let next = dot(&residual, &z);
        let ratio = next / rz;
        rz = next;
        for (d, z) in direction.iter_mut().zip(&z) {
            *d = z + ratio * *d;
        }
    }
    for ((s, x), f) in share.iter_mut().zip(&x).zip(&fixed) {
        if !*f {
            *s = x.clamp(0.0, 1.0);
        }
    }
    let mut slope = vec![Vec3::default(); cells];
    for &(a, b, d, w) in &links {
        let (Some(&sa), Some(&sb)) = (share.get(a), share.get(b)) else {
            continue;
        };
        let part = d * (w * (sb - sa) / d.dot(d));
        for cell in [a, b] {
            if let Some(g) = slope.get_mut(cell) {
                *g = *g + part;
            }
        }
    }
    let away = slope
        .into_iter()
        .map(|g| {
            let n = g.norm();
            if n > 0.0 { g * (-1.0 / n) } else { g }
        })
        .collect();
    Reach { share, away }
}

/// The jet of a nozzle whose walls end inside the domain, as the quasi-one-dimensional theory
/// has it once the gas has expanded without loss to the pressure of the outlet.
struct Jet {
    /// Where the walls end and the way the gas goes along the axis, 1 or -1.
    lip: f64,
    along: f64,
    radius: f64,
    p: f64,
    t: f64,
    speed: f64,
}

impl Jet {
    /// The jet of the driving inlet's gas, `None` when the walls reach the outlet, the nozzle is
    /// not choked, or the pressure outside holds a shock inside it.
    fn of(mesh: &RawPolyMesh, roles: &[(String, String, Role)], gas: &Gas) -> Option<Self> {
        let g = gas.gamma;
        let (p0, t0) = roles.iter().find_map(|(_, _, role)| match *role {
            Role::Inlet { p0, t0, .. } => Some((p0, t0)),
            _ => None,
        })?;
        let p = roles.iter().find_map(|(_, _, role)| match *role {
            Role::Outlet { p, .. } => Some(p),
            _ => None,
        })?;
        let points_on = |which: fn(&Role) -> bool| {
            mesh.patches
                .iter()
                .filter(move |patch| {
                    roles
                        .iter()
                        .any(|(name, _, role)| name == &patch.name && which(role))
                })
                .flat_map(|patch| patch.start_face..patch.start_face + patch.n_faces)
                .flat_map(|f| mesh.faces.face(f))
                .filter_map(|&i| mesh.points.get(i).copied())
        };
        let middle = |which: fn(&Role) -> bool| {
            let (sum, n) = points_on(which).fold((0.0, 0.0), |(s, n), q| (s + q.x, n + 1.0));
            (n > 0.0).then_some(sum / n)
        };
        let inlet = middle(|role| matches!(role, Role::Inlet { .. }))?;
        let along = (middle(|role| matches!(role, Role::Outlet { .. }))? - inlet).signum();
        let wall = |role: &Role| matches!(role, Role::Wall { .. });
        let last = |points: &mut dyn Iterator<Item = Vec3>| {
            points.fold(f64::NEG_INFINITY, |m, q| m.max(along * q.x))
        };
        let lip = last(&mut points_on(wall));
        let end = last(&mut points_on(|role| matches!(role, Role::Outlet { .. })));
        let length = end - along * inlet;
        let near = 1.0e-6 * length;
        if !(lip.is_finite() && length > 0.0 && end - lip > near) {
            return None;
        }
        let narrowest = |points: &mut dyn Iterator<Item = Vec3>| {
            points.fold(f64::INFINITY, |m, q| m.min(q.y.hypot(q.z)))
        };
        let throat = narrowest(&mut points_on(wall));
        let exit = narrowest(&mut points_on(wall).filter(|q| along * q.x > lip - near));
        if !(throat > 0.0 && exit.is_finite()) {
            return None;
        }
        let widening = (exit / throat).powi(2);
        let (_, behind_shock) = outlet_behind_shock(widening, widening, g);
        let mach = mach_of_pressure(p / p0, g);
        if mach <= 1.0 || p >= behind_shock * p0 {
            return None;
        }
        let t = t0 / (1.0 + 0.5 * (g - 1.0) * mach * mach);
        Some(Self {
            lip,
            along,
            radius: throat * area_ratio(mach, g).sqrt(),
            p,
            t,
            speed: mach * (g * gas.r * t).sqrt(),
        })
    }

    fn holds(&self, at: Vec3) -> bool {
        self.along * at.x > self.lip && at.y.hypot(at.z) < self.radius
    }
}

fn scalars(values: &[f64]) -> String {
    let mut s = format!("nonuniform List<scalar> {}\n(\n", values.len());
    for v in values {
        let _ = writeln!(s, "{v:?}");
    }
    s.push(')');
    s
}

/// The controls of the march. From the saved solution the explicit step holds it closest. From
/// the command's own start the explicit step does not bring the jet across the domain, so the
/// step is the implicit one. At `maxCo 5` the core of a jet with Spalart-Allmaras swings for ever;
/// at 2 it settles (`benchmarks/supersonic-jet-eggers`). Slope limiters that keep switching stop
/// the balance from closing, so they are held once the jet has taken its shape; the first order
/// has none.
fn march(from_saved_solution: bool, order: SpaceOrder) -> &'static str {
    match (from_saved_solution, order) {
        (true, _) => "maxCo           0.2;\nmaxDiffusionCo  0.1;\n",
        (false, SpaceOrder::Second) => {
            "maxCo           2;\nimplicit        yes;\nmaxDiffusionCo  5;\nfreezeLimiters  3000;\n"
        }
        (false, SpaceOrder::First) => {
            "maxCo           2;\nimplicit        yes;\nmaxDiffusionCo  5;\n"
        }
    }
}

/// The gradients of the viscous terms. A limiter on the velocity's switches for ever too; without
/// one on its own variable Spalart-Allmaras diverges.
fn gradients(from_saved_solution: bool) -> &'static str {
    if from_saved_solution {
        "    default         cellLimited Gauss linear 1;\n"
    } else {
        "    default         Gauss linear;\n    grad(nuTilda)   cellLimited Gauss linear 1;\n"
    }
}

/// Where a case says what it was made from.
pub(crate) const RECORD: &str = "fluent-import.json";

/// The files of a case, before its mesh, and what its boundaries became.
pub(crate) struct Composed {
    pub files: Vec<File>,
    gamma: f64,
    boundaries: Vec<FluentBoundary>,
    saved: bool,
}

/// Writes the case of `setup` on `mesh` (already a wedge) into `dir`.
pub(crate) fn write(
    dir: &Path,
    setup: &Setup,
    mesh: RawPolyMesh,
    start: Option<&Start>,
    options: &FluentOptions,
) -> Result<FluentCase> {
    let made = compose(setup, &mesh, start, options)?;
    files::write_all(dir, &made.files)?;
    let size = files::write_raw(dir, &mesh)?;
    Ok(FluentCase {
        created: Created {
            bare_faces: 0,
            cells: size.cells,
            points: size.points,
            solid_cells: 0,
            application: "vortiaCentralFoam",
        },
        viscous: setup.viscous,
        from_saved_solution: made.saved,
        gamma: made.gamma,
        boundaries: made.boundaries,
    })
}

/// The files of the case of `setup` on `mesh`, a wedge.
pub(crate) fn compose(
    setup: &Setup,
    mesh: &RawPolyMesh,
    start: Option<&Start>,
    options: &FluentOptions,
) -> Result<Composed> {
    let saved = start.is_some_and(|s| s.saved);
    let iterations = options.iterations;
    supported(setup, options.turbulence)?;
    if iterations == 0 || iterations > 10_000_000 {
        return invalid(format!(
            "the iterations must be between 1 and 10000000, not {iterations}"
        ));
    }
    let cells = cell_count(mesh);
    if cells == 0 || cells as u64 > MAX_CELLS {
        return invalid(format!(
            "the mesh has {cells} cells: a case has between 1 and {MAX_CELLS}"
        ));
    }
    let gas = gas(setup)?;
    let roles = roles(setup, mesh, options)?;
    let sst = options.turbulence != FluentTurbulence::AsInFluent;
    let viscous = sst || setup.viscous == Viscous::SpalartAllmaras;
    if sst && start.is_some() {
        return invalid("a k-omega SST case does not start from a saved solution yet");
    }
    let (g, r) = (gas.gamma, gas.r);

    // Without a saved solution the gas at rest is at the lowest state on the boundary.
    let rest = roles
        .iter()
        .filter_map(|(_, _, role)| match *role {
            Role::Inlet { p0, t0, .. } | Role::Reservoir { p0, t0, .. } => Some((p0, t0)),
            Role::Outlet { p, t0, .. } => Some((p, t0)),
            Role::Wall { .. } => None,
        })
        .fold((f64::INFINITY, 300.0), |a, b| if b.0 < a.0 { b } else { a });
    // Fluent's own cells carry `ratio` times the laminar kinematic viscosity where the
    // gas comes in (10.3 to 10.6 times for a ratio of 10 in the practice's data), not the
    // value whose eddy viscosity is `ratio` times the laminar one.
    let nu_of = |ratio: f64, p: f64, t: f64| ratio * gas.mu * r * t / p;
    let rest_ratio = roles
        .iter()
        .find_map(|(_, _, role)| match *role {
            Role::Outlet { ratio, .. } | Role::Reservoir { ratio, .. } => Some(ratio),
            _ => None,
        })
        .unwrap_or(1.0);

    let mut sst_start = (String::new(), String::new());
    // The boundaries' own: Fluent gives every one the same unless told otherwise.
    let rest_intensity = roles
        .iter()
        .find_map(|(_, _, role)| match *role {
            Role::Inlet { intensity, .. } => Some(intensity),
            _ => None,
        })
        .unwrap_or(0.05);
    let (p_text, t_text, u_text, nu_text) = match start {
        Some(s) => {
            let same = [s.p.len(), s.t.len(), s.axial.len(), s.radial.len()]
                .iter()
                .all(|n| *n == cells)
                && s.nu_tilda.as_ref().is_none_or(|v| v.len() == cells);
            if !same {
                return invalid(format!(
                    "the saved solution is not of the mesh's {cells} cells"
                ));
            }
            let physical = s.p.iter().chain(&s.t).all(|v| v.is_finite() && *v > 0.0)
                && s.axial.iter().chain(&s.radial).all(|v| v.is_finite())
                && s.nu_tilda
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite() && *v >= 0.0);
            if !physical {
                return invalid(
                    "the saved solution has a pressure or a temperature that is not above zero, or a number that is not finite",
                );
            }
            let mut u = format!("nonuniform List<vector> {cells}\n(\n");
            for (a, b) in s.axial.iter().zip(&s.radial) {
                let _ = writeln!(u, "({a:?} {b:?} 0)");
            }
            u.push(')');
            let nu = match (&s.nu_tilda, viscous) {
                (Some(v), _) => scalars(v),
                (None, true) => {
                    return invalid("the saved solution has no turbulent viscosity (SV_NUT)");
                }
                (None, false) => String::new(),
            };
            (scalars(&s.p), scalars(&s.t), u, nu)
        }
        None => {
            // The gas of the driving inlet, expanded without loss to the pressure its share
            // of each cell gives and moving down that share; everywhere else the gas at rest.
            // A nozzle then starts already flowing into still surroundings: started at rest,
            // its first wave crosses the whole domain and can leave it in another state.
            let (p0, t0) = roles
                .iter()
                .find_map(|(_, _, role)| match *role {
                    Role::Inlet { p0, t0, .. } => Some((p0, t0)),
                    _ => None,
                })
                .unwrap_or(rest);
            let reach = reach(mesh, &roles, cells);
            let exponent = (g - 1.0) / g;
            let mut p = Vec::with_capacity(cells);
            let mut t = Vec::with_capacity(cells);
            // A jet that has to cross still surroundings by itself pushes them aside and takes
            // many times longer to reach the outlet than to settle once it is there.
            let jet = Jet::of(mesh, &roles, &gas);
            let centres = crate::revolved::cell_centres(mesh);
            let mut u = format!("nonuniform List<vector> {cells}\n(\n");
            let mut speeds = Vec::with_capacity(cells);
            for ((share, away), at) in reach.share.iter().zip(&reach.away).zip(&centres) {
                if let Some(jet) = jet.as_ref().filter(|jet| jet.holds(*at)) {
                    p.push(jet.p);
                    t.push(jet.t);
                    speeds.push(jet.speed);
                    let _ = writeln!(u, "({:?} 0.0 0.0)", jet.along * jet.speed);
                    continue;
                }
                let pressure = rest.0 * (p0 / rest.0).powf(*share);
                p.push(pressure);
                if *share > INLET_GAS_SHARE && p0 > rest.0 {
                    let expanded = t0 * (pressure / p0).powf(exponent);
                    let speed = (2.0 * gas.cp * (t0 - expanded)).max(0.0).sqrt();
                    let v = *away * speed;
                    t.push(expanded);
                    speeds.push(speed);
                    let _ = writeln!(u, "({:?} {:?} {:?})", v.x, v.y, v.z);
                } else {
                    t.push(rest.1);
                    speeds.push(0.0);
                    u.push_str("(0.0 0.0 0.0)\n");
                }
            }
            u.push(')');
            if sst {
                // The intensity and the ratio of the driving gas everywhere it starts moving.
                // Gas at rest starts with the turbulence of a breath of air of 1 m/s.
                let mut k = Vec::with_capacity(cells);
                let mut omega = Vec::with_capacity(cells);
                for ((p, t), speed) in p.iter().zip(&t).zip(&speeds) {
                    let speed2 = (speed * speed).max(1.0);
                    let here = 1.5 * rest_intensity * rest_intensity * speed2;
                    k.push(here);
                    omega.push(here / nu_of(rest_ratio, *p, *t));
                }
                sst_start = (scalars(&k), scalars(&omega));
            }
            (
                scalars(&p),
                scalars(&t),
                u,
                format!("uniform {:?}", nu_of(rest_ratio, rest.0, rest.1)),
            )
        }
    };

    let field =
        |class: &str, name: &str, dims: &str, internal: &str, body: &dyn Fn(&Role) -> String| {
            let mut s = header(class, "", name);
            let _ = write!(
                s,
                "dimensions      {dims};\n\ninternalField   {internal};\n\nboundaryField\n{{\n"
            );
            for patch in &mesh.patches {
                let text = match patch.kind.as_str() {
                    "wedge" => "type            wedge;".to_owned(),
                    "empty" => "type            empty;".to_owned(),
                    _ => match roles.iter().find(|(n, _, _)| n == &patch.name) {
                        Some((_, _, role)) => body(role),
                        // A patch without faces.
                        None => "type            zeroGradient;".to_owned(),
                    },
                };
                let _ = write!(s, "    {}\n    {{\n", patch.name);
                for line in text.lines() {
                    let _ = writeln!(s, "        {line}");
                }
                s.push_str("    }\n");
            }
            s.push_str("}\n");
            s
        };
    let zero = || "type            zeroGradient;".to_owned();
    let open_velocity = || {
        "type            pressureInletOutletVelocity;\nvalue           uniform (0 0 0);".to_owned()
    };
    let calculated = || "type            calculated;\nvalue           uniform 0;".to_owned();

    let mut out = vec![
        File {
            path: "0/p",
            text: field(
                "volScalarField",
                "p",
                "[1 -1 -2 0 0 0 0]",
                &p_text,
                &|role| match *role {
                    Role::Inlet { p0, .. } | Role::Reservoir { p0, .. } => total_pressure(p0, g),
                    Role::Outlet { p, .. } => crate::revolved::pressure_outlet(p, g, r),
                    Role::Wall { .. } => zero(),
                },
            ),
        },
        File {
            path: "0/T",
            text: field(
                "volScalarField",
                "T",
                "[0 0 0 1 0 0 0]",
                &t_text,
                &|role| match *role {
                    Role::Inlet { t0, .. } => total_temperature("totalTemperature", t0, g),
                    Role::Reservoir { t0, .. } | Role::Outlet { t0, .. } => {
                        total_temperature("inletOutletTotalTemperature", t0, g)
                    }
                    Role::Wall {
                        temperature: Some(t),
                    } => format!("type            fixedValue;\nvalue           uniform {t:?};"),
                    Role::Wall { .. } => zero(),
                },
            ),
        },
        File {
            path: "0/U",
            text: field(
                "volVectorField",
                "U",
                "[0 1 -1 0 0 0 0]",
                &u_text,
                &|role| match *role {
                    Role::Inlet { .. } => open_velocity(),
                    Role::Outlet { p, t0, .. } => outlet_velocity(t0, p, g, r),
                    Role::Reservoir { p0, t0, .. } => far_field_velocity(t0, p0, g, r),
                    Role::Wall { .. } if viscous => "type            noSlip;".to_owned(),
                    Role::Wall { .. } => "type            slip;".to_owned(),
                },
            ),
        },
        File {
            path: "constant/thermophysicalProperties",
            text: format!(
                "{}thermoType\n{{\n    type            hePsiThermo;\n    mixture         pureMixture;\n    transport       const;\n    thermo          hConst;\n    equationOfState perfectGas;\n    specie          specie;\n    energy          sensibleInternalEnergy;\n}}\n\nmixture\n{{\n    specie\n    {{\n        molWeight       {:?};\n    }}\n    thermodynamics\n    {{\n        Cp              {:?};\n        Hf              0;\n    }}\n    transport\n    {{\n        mu              {:?};\n        Pr              {:?};\n    }}\n}}\n",
                header("dictionary", "constant", "thermophysicalProperties"),
                gas.mol_weight,
                gas.cp,
                gas.mu,
                gas.prandtl
            ),
        },
        File {
            path: "constant/turbulenceProperties",
            text: format!(
                "{}{}",
                header("dictionary", "constant", "turbulenceProperties"),
                if sst {
                    if options.turbulence == FluentTurbulence::KOmegaSstCompressible {
                        "simulationType  RAS;\n\nRAS\n{\n    RASModel        kOmegaSST;\n    kOmegaSSTCoeffs { compressibilityEffects SuzenHoffmann; }\n    turbulence      on;\n    printCoeffs     on;\n}\n"
                    } else {
                        "simulationType  RAS;\n\nRAS\n{\n    RASModel        kOmegaSST;\n    turbulence      on;\n    printCoeffs     on;\n}\n"
                    }
                } else if viscous {
                    "simulationType  RAS;\n\nRAS\n{\n    RASModel        SpalartAllmaras;\n    turbulence      on;\n    printCoeffs     on;\n}\n"
                } else {
                    "simulationType  laminar;\n"
                }
            ),
        },
        File {
            path: "system/fvSchemes",
            text: format!(
                "{}fluxScheme      {flux};\n\nddtSchemes\n{{\n    default         localEuler;\n}}\n\ngradSchemes\n{{\n{gradients}}}\n\ndivSchemes\n{{\n    default         none;\n    div(tauMC)      Gauss linear;\n{}}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear limited 0.5;\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n    reconstruct(rho) {limiter};\n    reconstruct(U)  {limiter};\n    reconstruct(T)  {limiter};\n}}\n\nsnGradSchemes\n{{\n    default         limited 0.5;\n}}\n{}",
                header("dictionary", "system", "fvSchemes"),
                if sst {
                    "    div(phi,k)      bounded Gauss upwind;\n    div(phi,omega)  bounded Gauss upwind;\n    div(((rho*nuEff)*dev2(T(grad(U))))) Gauss linear;\n"
                } else if viscous {
                    "    div(phi,nuTilda) bounded Gauss upwind;\n    div(((rho*nuEff)*dev2(T(grad(U))))) Gauss linear;\n"
                } else {
                    ""
                },
                if viscous {
                    "\nwallDist\n{\n    method          meshWave;\n}\n"
                } else {
                    ""
                },
                gradients = gradients(saved),
                limiter = options.order.scheme(),
                flux = options.order.flux(),
            ),
        },
        File {
            path: "system/fvSolution",
            text: format!(
                "{}solvers\n{{\n    \"(rho|rhoU|rhoE)\"\n    {{\n        solver          diagonal;\n    }}\n    \"{}\"\n    {{\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-9;\n        relTol          0;\n    }}\n}}\n",
                header("dictionary", "system", "fvSolution"),
                if sst {
                    "(U|e|k|omega)"
                } else if viscous {
                    "(U|e|nuTilda)"
                } else {
                    "(U|e)"
                }
            ),
        },
        File {
            path: "system/controlDict",
            text: format!(
                "{}application     vortiaCentralFoam;\nstartFrom       startTime;\nstartTime       0;\nendTime         {end};\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   {end};\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  9;\nwriteCompression off;\ntimeFormat      general;\ntimePrecision   9;\n{march}maxDeltaT       0.001;\nrDeltaTSmoothingCoeff 0.5;\nnoSwirl         true;\n",
                header("dictionary", "system", "controlDict"),
                end = iterations,
                march = march(saved, options.order)
            ),
        },
    ];
    if sst {
        out.push(File {
            path: "0/k",
            text: field(
                "volScalarField",
                "k",
                "[0 2 -2 0 0 0 0]",
                &sst_start.0,
                &|role| match *role {
                    Role::Inlet { intensity, .. }
                    | Role::Reservoir { intensity, .. }
                    | Role::Outlet { intensity, .. } => format!(
                        "type            turbulentIntensityKineticEnergyInlet;\nintensity       {intensity:?};\nvalue           uniform 1;"
                    ),
                    Role::Wall { .. } => {
                        "type            kqRWallFunction;\nvalue           uniform 1;".to_owned()
                    }
                },
            ),
        });
        out.push(File {
            path: "0/omega",
            text: field(
                "volScalarField",
                "omega",
                "[0 0 -1 0 0 0 0]",
                &sst_start.1,
                &|role| match *role {
                    Role::Inlet { ratio, .. }
                    | Role::Reservoir { ratio, .. }
                    | Role::Outlet { ratio, .. } => format!(
                        "type            turbulentViscosityRatioFrequencyInlet;\nviscosityRatio  {ratio:?};\nvalue           uniform 1000;"
                    ),
                    Role::Wall { .. } => {
                        "type            omegaWallFunction;\nvalue           uniform 1000;".to_owned()
                    }
                },
            ),
        });
    } else if viscous {
        out.push(File {
            path: "0/nuTilda",
            text: field(
                "volScalarField",
                "nuTilda",
                "[0 2 -1 0 0 0 0]",
                &nu_text,
                &|role| match *role {
                    Role::Inlet { p0, t0, ratio, .. } | Role::Reservoir { p0, t0, ratio, .. } => {
                        viscosity_ratio(ratio * gas.mu, nu_of(ratio, p0, t0))
                    }
                    Role::Outlet { p, t0, ratio, .. } => {
                        viscosity_ratio(ratio * gas.mu, nu_of(ratio, p, t0))
                    }
                    Role::Wall { .. } => {
                        "type            fixedValue;\nvalue           uniform 0;".to_owned()
                    }
                },
            ),
        });
    }
    if viscous {
        out.push(File {
            path: "0/nut",
            text: field(
                "volScalarField",
                "nut",
                "[0 2 -1 0 0 0 0]",
                "uniform 0",
                &|role| match role {
                    Role::Wall { .. } if sst => {
                        "type            nutkWallFunction;\nvalue           uniform 0;".to_owned()
                    }
                    Role::Wall { .. } => {
                        "type            nutUSpaldingWallFunction;\nvalue           uniform 0;"
                            .to_owned()
                    }
                    _ => calculated(),
                },
            ),
        });
        out.push(File {
            path: "0/alphat",
            text: field(
                "volScalarField",
                "alphat",
                "[1 -1 -1 0 0 0 0]",
                "uniform 0",
                &|role| match role {
                    Role::Wall { .. } => "type            compressible::alphatWallFunction;\nPrt             0.85;\nvalue           uniform 0;".to_owned(),
                    _ => calculated(),
                },
            ),
        });
    }

    let boundaries: Vec<FluentBoundary> = roles
        .iter()
        .map(|(patch, kind, role)| FluentBoundary {
            patch: patch.clone(),
            kind: kind.clone(),
            condition: match *role {
                Role::Inlet { p0, t0, .. } => {
                    format!("total pressure {p0} Pa, total temperature {t0} K")
                }
                Role::Reservoir { p0, t0, .. } => {
                    format!("still gas at {p0} Pa and {t0} K, open both ways")
                }
                Role::Outlet { p, t0, .. } => format!(
                    "pressure {p} Pa where the gas leaves below the speed of sound, {t0} K for what comes back"
                ),
                Role::Wall {
                    temperature: Some(t),
                } => format!("no-slip wall held at {t} K, with wall functions"),
                Role::Wall { .. } if viscous => "no-slip adiabatic wall with wall functions".to_owned(),
                Role::Wall { .. } => "slip wall".to_owned(),
            },
        })
        .collect();
    let mut record = format!(
        "{{\n  \"schema\": 1,\n  \"model\": \"{}\",\n  \"fromSavedSolution\": {},\n  \"gamma\": {:?},\n  \"gasConstant\": {:?},\n  \"operatingPressure\": {:?},\n  \"boundaries\": [\n",
        if sst {
            "k-omega SST"
        } else if viscous {
            "Spalart-Allmaras"
        } else {
            "inviscid"
        },
        saved,
        g,
        r,
        setup.operating_pressure
    );
    for (i, b) in boundaries.iter().enumerate() {
        let _ = writeln!(
            record,
            "    {{ \"patch\": \"{}\", \"fluentType\": \"{}\", \"condition\": \"{}\" }}{}",
            b.patch,
            b.kind,
            b.condition,
            if i + 1 < boundaries.len() { "," } else { "" }
        );
    }
    record.push_str("  ]\n}\n");
    out.push(File {
        path: RECORD,
        text: record,
    });

    Ok(Composed {
        files: out,
        gamma: g,
        boundaries,
        saved,
    })
}
