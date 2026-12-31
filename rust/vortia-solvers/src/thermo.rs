//! A compressible gas: its equation of state, its energy and transport, and
//! the fields that follow from the temperature and pressure.
//!
//! Derived from OpenFOAM v1912's `hePsiThermo`, `heThermo`, `species::thermo`,
//! `hConstThermo`, `perfectGas`, `constTransport`, and the `fixedEnergy` and
//! `gradientEnergy` conditions (OpenFOAM, GPL-3.0-or-later), each in
//! OpenFOAM's order and arithmetic so the fields agree with OpenFOAM's to
//! rounding. The engine has the one combination the nozzle cases use: a
//! single perfect gas with constant `Cp`, `μ` and `Pr`.

use vortia_core::Vec3;
use vortia_fields::{Data, ScalarField};
use vortia_foamfile::Dictionary;
use vortia_fv::par;
use vortia_fv::{Boundary, FvGeometry, ScalarBc};
use vortia_mesh::{Patch, PatchKind, PolyMesh};

use crate::case::{Case, check_dimensions, read_dict};
use crate::error::{Result, SolverError};

/// Avogadro's number and Boltzmann's constant, as OpenFOAM v1912 takes
/// them; the universal gas constant is their product, per kmol.
const N_A: f64 = 6.022_141_793_0e23;
const K_B: f64 = 1.380_65e-23;
/// The relative tolerance and iteration limit of the temperature's Newton
/// iteration (`species::thermo`'s `tol_` and `maxIter_`).
const T_TOL: f64 = 1.0e-4;
const T_MAX_ITER: usize = 100;

pub(crate) const TEMPERATURE: [i32; 7] = [0, 0, 0, 1, 0, 0, 0];
pub(crate) const PRESSURE: [i32; 7] = [1, -1, -2, 0, 0, 0, 0];
pub(crate) const DENSITY: [i32; 7] = [1, -3, 0, 0, 0, 0, 0];

/// Which energy the equation is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Energy {
    /// `sensibleInternalEnergy`, the field `e`.
    Internal,
    /// `sensibleEnthalpy`, the field `h`.
    Enthalpy,
}

impl Energy {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Internal => "e",
            Self::Enthalpy => "h",
        }
    }
}

/// How the viscosity follows the temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Transport {
    /// `const`: the viscosity (zero for an inviscid gas) and `1/Pr`.
    Constant { mu: f64, r_pr: f64 },
    /// `sutherland`: `μ = As √T / (1 + Ts/T)`, with the conductivity of the modified Eucken
    /// relation, `κ = μ Cv (1.32 + 1.77 R/Cv)`.
    Sutherland { a: f64, ts: f64 },
}

/// A perfect gas with constant `Cp`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Gas {
    pub(crate) energy: Energy,
    r: f64,
    cp: f64,
    transport: Transport,
}

impl Gas {
    /// Reads `constant/thermophysicalProperties`, refusing what the engine
    /// does not have.
    pub(crate) fn read(case: &Case) -> Result<Self> {
        Self::read_with(case, false)
    }

    /// As [`read`](Self::read), taking a zero `mu` (an inviscid gas) when
    /// `inviscid_ok`.
    pub(crate) fn read_with(case: &Case, inviscid_ok: bool) -> Result<Self> {
        let d = read_dict(&case.dir.join("constant").join("thermophysicalProperties"))?;
        let thermo = d.dict("thermoType").ok_or_else(|| {
            SolverError::Setup("thermophysicalProperties has no thermoType".into())
        })?;
        for (key, want) in [
            ("type", "hePsiThermo"),
            ("mixture", "pureMixture"),
            ("thermo", "hConst"),
            ("equationOfState", "perfectGas"),
            ("specie", "specie"),
        ] {
            let got = thermo.word(key).unwrap_or("");
            if got != want {
                return Err(SolverError::Setup(format!(
                    "thermoType {key} '{got}' is not supported yet; use {want}"
                )));
            }
        }
        let law = thermo.word("transport").unwrap_or("");
        if !matches!(law, "const" | "sutherland") {
            return Err(SolverError::Setup(format!(
                "thermoType transport '{law}' is not supported yet; use const or sutherland"
            )));
        }
        let energy = match thermo.word("energy") {
            Some("sensibleInternalEnergy") => Energy::Internal,
            Some("sensibleEnthalpy") => Energy::Enthalpy,
            other => {
                return Err(SolverError::Setup(format!(
                    "energy '{}' is not supported yet; use sensibleInternalEnergy or \
                     sensibleEnthalpy",
                    other.unwrap_or("")
                )));
            }
        };
        let mixture = d
            .dict("mixture")
            .ok_or_else(|| SolverError::Setup("thermophysicalProperties has no mixture".into()))?;
        let get = |sub: &str, key: &str| -> Result<f64> {
            mixture
                .dict(sub)
                .and_then(|s: &Dictionary| s.scalar(key))
                .filter(|v| v.is_finite())
                .ok_or_else(|| SolverError::Setup(format!("mixture has no {sub}/{key}")))
        };
        let positive = |what: &str, v: f64| {
            if v > 0.0 {
                Ok(v)
            } else {
                Err(SolverError::Setup(format!(
                    "{what} must be positive, not {v}"
                )))
            }
        };
        let w = positive("molWeight", get("specie", "molWeight")?)?;
        let cp = positive("Cp", get("thermodynamics", "Cp")?)?;
        let transport = if law == "sutherland" {
            Transport::Sutherland {
                a: positive("As", get("transport", "As")?)?,
                ts: positive("Ts", get("transport", "Ts")?)?,
            }
        } else {
            let mu = if inviscid_ok {
                let mu = get("transport", "mu")?;
                if mu < 0.0 {
                    return Err(SolverError::Setup(format!(
                        "mu must not be negative, not {mu}"
                    )));
                }
                mu
            } else {
                positive("mu", get("transport", "mu")?)?
            };
            let pr = positive("Pr", get("transport", "Pr")?)?;
            Transport::Constant { mu, r_pr: 1.0 / pr }
        };
        let rr = 1.0e3 * (N_A * K_B);
        let gas = Self {
            energy,
            r: rr / w,
            cp,
            transport,
        };
        if gas.cp - gas.r <= 0.0 {
            return Err(SolverError::Setup(format!(
                "Cp {cp} must be above the gas constant {}",
                gas.r
            )));
        }
        Ok(gas)
    }

    pub(crate) fn rho(&self, p: f64, t: f64) -> f64 {
        p / (self.r * t)
    }

    pub(crate) fn psi(&self, _p: f64, t: f64) -> f64 {
        1.0 / (self.r * t)
    }

    fn cp(&self) -> f64 {
        self.cp
    }

    fn cv(&self) -> f64 {
        self.cp() - self.r
    }

    /// `Cp/Cpv`: γ for internal energy, 1 for enthalpy.
    pub(crate) fn cp_by_cpv(&self) -> f64 {
        match self.energy {
            Energy::Internal => {
                let cp = self.cp();
                cp / (cp - self.r)
            }
            Energy::Enthalpy => 1.0,
        }
    }

    /// The heat capacity of the energy solved for.
    fn cpv(&self) -> f64 {
        match self.energy {
            Energy::Internal => self.cv(),
            Energy::Enthalpy => self.cp(),
        }
    }

    /// Sensible enthalpy; OpenFOAM v1912's `hConst` measures it from 0 K.
    fn hs(&self, t: f64) -> f64 {
        self.cp * t
    }

    fn es(&self, p: f64, t: f64) -> f64 {
        self.hs(t) - p / self.rho(p, t)
    }

    /// The energy solved for at `p` and `t`.
    pub(crate) fn he(&self, p: f64, t: f64) -> f64 {
        match self.energy {
            Energy::Internal => self.es(p, t),
            Energy::Enthalpy => self.hs(t),
        }
    }

    /// The temperature with energy `he` at `p`, by Newton's method from
    /// `t0`, as `species::thermo::T`.
    pub(crate) fn the(&self, he: f64, p: f64, t0: f64) -> Result<f64> {
        if t0.is_nan() || t0 < 0.0 {
            return Err(SolverError::Setup(format!(
                "negative initial temperature {t0}"
            )));
        }
        let tol = t0 * T_TOL;
        let mut t_new = t0;
        let mut iter = 0;
        loop {
            let t = t_new;
            t_new = t - (self.he(p, t) - he) / self.cpv();
            if !t_new.is_finite() {
                return Err(SolverError::Setup(format!(
                    "the temperature diverged from energy {he} at pressure {p}"
                )));
            }
            if t_new <= 0.0 {
                return Err(SolverError::Setup(format!(
                    "the temperature {t_new} from energy {he} at pressure {p} is not positive"
                )));
            }
            if iter > T_MAX_ITER {
                return Err(SolverError::Setup(format!(
                    "the temperature did not converge from energy {he} at pressure {p}"
                )));
            }
            iter += 1;
            if (t_new - t).abs() <= tol {
                return Ok(t_new);
            }
        }
    }

    /// Whether the gas has no viscosity at any temperature.
    pub(crate) fn inviscid(&self) -> bool {
        matches!(self.transport, Transport::Constant { mu, .. } if mu <= 0.0)
    }

    /// The viscosity at `t`, a positive temperature.
    pub(crate) fn mu(&self, t: f64) -> f64 {
        match self.transport {
            Transport::Constant { mu, .. } => mu,
            Transport::Sutherland { a, ts } => a * t.sqrt() / (1.0 + ts / t),
        }
    }

    /// `α = κ/Cp`: `μ/Pr` at a constant Prandtl number.
    pub(crate) fn alphah(&self, t: f64) -> f64 {
        match self.transport {
            Transport::Constant { mu, r_pr } => mu * r_pr,
            Transport::Sutherland { .. } => {
                self.mu(t) * (1.32 * self.cv() + 1.77 * self.r) / self.cp
            }
        }
    }
}

/// How each patch treats the temperature.
#[derive(Debug, Clone, PartialEq)]
enum TKind {
    Fixed,
    ZeroGradient,
    Empty,
    /// `totalTemperature`: `T0` and `γ` as the file gives them.
    Total {
        t0: Vec<f64>,
        gamma: f64,
    },
    /// `inletOutlet`: the temperature of what flows in.
    InletOutlet {
        inlet: Vec<f64>,
    },
    /// `inletOutletTotalTemperature`: the total temperature `T0` of what
    /// flows in, brought down to a static one by its speed.
    InletOutletTotal {
        t0: Vec<f64>,
        gamma: f64,
    },
}

impl TKind {
    /// The temperature a condition that follows the flow gives on face `i`
    /// of its patch, from the temperature of the cell beside it, the
    /// compressibility and velocity on the face and the mass flux through
    /// it: `totalTemperature`'s `T0/(1 + ½ ψ (γ−1)/γ (1 − pos0(φ)) |U|²)`,
    /// `inletOutlet`'s switch between its inlet value and the cell's and
    /// `inletOutletTotalTemperature`'s between the static form of `T0` and
    /// the cell's.
    fn follow_flow(&self, i: usize, cell: Option<f64>, psi: f64, u: Vec3, phi: f64) -> Option<f64> {
        let mixed = |reference: f64| {
            let fraction = 1.0 - pos0(phi);
            fraction * reference + (1.0 - fraction) * cell.unwrap_or(0.0)
        };
        match self {
            Self::Total { t0, gamma } => {
                let g_m1_by_g = (gamma - 1.0) / gamma;
                Some(
                    t0.get(i).copied()?
                        / (1.0 + 0.5 * psi * g_m1_by_g * (1.0 - pos0(phi)) * u.dot(u)),
                )
            }
            Self::InletOutlet { inlet } => Some(mixed(inlet.get(i).copied()?)),
            Self::InletOutletTotal { t0, gamma } => {
                let g_m1_by_g = (gamma - 1.0) / gamma;
                Some(mixed(
                    t0.get(i).copied()? / (1.0 + 0.5 * psi * g_m1_by_g * u.dot(u)),
                ))
            }
            Self::Fixed | Self::ZeroGradient | Self::Empty => None,
        }
    }

    /// OpenFOAM's `fixesValue`: `fixedValue` and `mixed` conditions do.
    fn fixes_value(&self) -> bool {
        !matches!(self, Self::ZeroGradient | Self::Empty)
    }
}

/// A patch's entry `key` as one value per face.
fn patch_values(settings: &Dictionary, key: &str, patch: &Patch) -> Result<Vec<f64>> {
    settings
        .values(key)
        .map(|v| Data::<f64>::parse(v, key))
        .transpose()?
        .and_then(|d| d.expand(patch.size))
        .ok_or_else(|| {
            SolverError::Setup(format!(
                "T: patch '{}' needs '{key}' with {} items",
                patch.name, patch.size
            ))
        })
}

/// What the conditions that follow the flow read: the velocity on the
/// boundary faces and the mass flux on every face.
pub(crate) struct Flow<'a> {
    pub(crate) u_b: &'a [Option<Vec3>],
    pub(crate) phi: &'a [f64],
}

/// `pos0`: 1 where `x` is not negative.
fn pos0(x: f64) -> f64 {
    if x >= 0.0 { 1.0 } else { 0.0 }
}

/// The temperature, the energy and the properties that follow from them,
/// in every cell and on every boundary face (`None` on empty faces).
#[derive(Clone)]
pub(crate) struct Thermo {
    pub(crate) gas: Gas,
    file: ScalarField,
    kinds: Vec<TKind>,
    pub(crate) t: Vec<f64>,
    pub(crate) t_b: Vec<Option<f64>>,
    pub(crate) he: Vec<f64>,
    pub(crate) he_b: Vec<Option<f64>>,
    pub(crate) psi: Vec<f64>,
    pub(crate) psi_b: Vec<Option<f64>>,
    pub(crate) mu: Vec<f64>,
    pub(crate) mu_b: Vec<Option<f64>>,
    pub(crate) alpha: Vec<f64>,
    pub(crate) alpha_b: Vec<Option<f64>>,
}

impl Thermo {
    /// Reads `T` from `dir` and sets up the energy from it at pressure
    /// `p` (cells) and `p_b` (boundary faces), as the constructors of
    /// `heThermo` and `hePsiThermo` do.
    pub(crate) fn read(
        gas: Gas,
        mesh: &PolyMesh,
        dir: &std::path::Path,
        (p, p_b): (&[f64], &[Option<f64>]),
    ) -> Result<Self> {
        let file = ScalarField::read(dir.join("T"))?;
        check_dimensions("T", &file.dimensions, TEMPERATURE)?;
        vortia_fv::bc::check_solvable(&file)?;
        file.check_against(mesh)?;
        let t = file
            .internal
            .expand(mesh.n_cells())
            .ok_or_else(|| SolverError::Setup("T does not fit the mesh".into()))?;
        let mut kinds = Vec::new();
        let mut t_b = Vec::new();
        for patch in mesh.patches() {
            let pf = file.patch_field(patch).ok_or_else(|| {
                SolverError::Setup(format!("T: no condition for patch '{}'", patch.name))
            })?;
            let kind = match pf.kind.as_str() {
                "fixedValue" => TKind::Fixed,
                "zeroGradient" | "wedge" | "symmetry" | "symmetryPlane" => TKind::ZeroGradient,
                "empty" => TKind::Empty,
                "totalTemperature" | "inletOutletTotalTemperature" => {
                    for (key, default) in [("U", "U"), ("phi", "phi"), ("psi", "thermo:psi")] {
                        if pf.settings.word(key).is_some_and(|w| w != default) {
                            return Err(SolverError::Setup(format!(
                                "T: {} on '{}' with another {key} is not supported yet",
                                pf.kind, patch.name
                            )));
                        }
                    }
                    let t0 = patch_values(&pf.settings, "T0", patch)?;
                    let gamma = pf
                        .settings
                        .scalar("gamma")
                        .filter(|g| *g > 1.0 && g.is_finite())
                        .ok_or_else(|| {
                            SolverError::Setup(format!(
                                "T: {} on '{}' needs a 'gamma' above 1",
                                pf.kind, patch.name
                            ))
                        })?;
                    if pf.kind == "totalTemperature" {
                        TKind::Total { t0, gamma }
                    } else {
                        TKind::InletOutletTotal { t0, gamma }
                    }
                }
                "inletOutlet" => {
                    if pf.settings.word("phi").is_some_and(|w| w != "phi") {
                        return Err(SolverError::Setup(format!(
                            "T: inletOutlet on '{}' with another phi is not supported yet",
                            patch.name
                        )));
                    }
                    TKind::InletOutlet {
                        inlet: patch_values(&pf.settings, "inletValue", patch)?,
                    }
                }
                other => {
                    return Err(SolverError::Setup(format!(
                        "T: '{other}' on patch '{}' is not supported yet",
                        patch.name
                    )));
                }
            };
            if (patch.kind == PatchKind::Empty) != (kind == TKind::Empty)
                || (patch.kind == PatchKind::Wedge) != (pf.kind == "wedge")
                || is_symmetry_condition(&pf.kind) != is_symmetry_patch(&patch.kind)
            {
                return Err(SolverError::Setup(format!(
                    "T: patch '{}' is {} but its condition is '{}'",
                    patch.name,
                    patch.kind.name(),
                    pf.kind
                )));
            }
            // A totalTemperature without a `value` starts from T0.
            let given = match (&pf.value, &kind) {
                (None, TKind::Total { t0, .. } | TKind::InletOutletTotal { t0, .. }) => {
                    Some(t0.clone())
                }
                (value, _) => value.as_ref().and_then(|d| d.expand(patch.size)),
            };
            if matches!(
                kind,
                TKind::Fixed | TKind::Total { .. } | TKind::InletOutletTotal { .. }
            ) && given.is_none()
            {
                return Err(SolverError::Setup(format!(
                    "T: patch '{}' needs a 'value' of {} items",
                    patch.name, patch.size
                )));
            }
            for (i, f) in patch.faces().enumerate() {
                let inside = mesh.owner().get(f).and_then(|&c| t.get(c)).copied();
                t_b.push(match &kind {
                    TKind::Empty => None,
                    TKind::Fixed | TKind::Total { .. } => {
                        given.as_ref().and_then(|v| v.get(i).copied())
                    }
                    TKind::ZeroGradient => inside,
                    TKind::InletOutletTotal { .. } => {
                        given.as_ref().and_then(|v| v.get(i).copied())
                    }
                    TKind::InletOutlet { inlet } => given
                        .as_ref()
                        .and_then(|v| v.get(i).copied())
                        .or_else(|| inlet.get(i).copied()),
                });
            }
            kinds.push(kind);
        }
        let he: Vec<f64> = t.iter().zip(p).map(|(&t, &p)| gas.he(p, t)).collect();
        let he_b = t_b
            .iter()
            .zip(p_b)
            .map(|(t, p)| t.zip(*p).map(|(t, p)| gas.he(p, t)))
            .collect();
        let n = mesh.n_cells();
        let nb = t_b.len();
        let mut thermo = Self {
            gas,
            file,
            kinds,
            t,
            t_b,
            he,
            he_b,
            psi: vec![0.0; n],
            psi_b: vec![None; nb],
            mu: vec![0.0; n],
            mu_b: vec![None; nb],
            alpha: vec![0.0; n],
            alpha_b: vec![None; nb],
        };
        thermo.correct(mesh, p, p_b)?;
        Ok(thermo)
    }

    /// `hePsiThermo::calculate`: the temperature from the energy, then the
    /// properties, in the cells and on the boundary. A fixed temperature
    /// sets the energy on its faces; elsewhere the energy sets the
    /// temperature.
    pub(crate) fn correct(
        &mut self,
        mesh: &PolyMesh,
        p: &[f64],
        p_b: &[Option<f64>],
    ) -> Result<()> {
        let gas = self.gas;
        let t = par::of3(&self.he, p, &self.t, |&he, &p, &t| {
            gas.the(he, p, t).unwrap_or(f64::NAN)
        });
        // The first one without a temperature says why.
        if let Some(i) = t.iter().position(|t| t.is_nan())
            && let (Some(&he), Some(&p), Some(&t)) = (self.he.get(i), p.get(i), self.t.get(i))
        {
            gas.the(he, p, t)?;
        }
        self.psi = par::of2(p, &t, |&p, &t| gas.psi(p, t));
        self.mu = par::of(&t, |&t| gas.mu(t));
        self.alpha = par::of(&t, |&t| gas.alphah(t));
        self.t = t;
        let mut k = 0;
        for (patch, kind) in mesh.patches().iter().zip(&self.kinds) {
            for _ in 0..patch.size {
                let (Some(t), Some(he), Some(&p)) =
                    (self.t_b.get_mut(k), self.he_b.get_mut(k), p_b.get(k))
                else {
                    k += 1;
                    continue;
                };
                if let (Some(tv), Some(hv), Some(p)) = (t.as_mut(), he.as_mut(), p) {
                    if kind.fixes_value() {
                        *hv = gas.he(p, *tv);
                    } else {
                        *tv = gas.the(*hv, p, *tv)?;
                    }
                    let tv = *tv;
                    if let (Some(psi), Some(mu), Some(alpha)) = (
                        self.psi_b.get_mut(k),
                        self.mu_b.get_mut(k),
                        self.alpha_b.get_mut(k),
                    ) {
                        *psi = Some(gas.psi(p, tv));
                        *mu = Some(gas.mu(tv));
                        *alpha = Some(gas.alphah(tv));
                    }
                }
                k += 1;
            }
        }
        Ok(())
    }

    /// Sets the energy of the cells and evaluates its conditions as
    /// `e.correctBoundaryConditions()` does for `fixedEnergy` and
    /// `gradientEnergy` (a zero-gradient temperature keeps the cell's
    /// energy on its faces), then `hePsiThermo::calculate` at `p`.
    pub(crate) fn set_energy(
        &mut self,
        mesh: &PolyMesh,
        he: Vec<f64>,
        p: &[f64],
        p_b: &[Option<f64>],
        flow: &Flow<'_>,
    ) -> Result<()> {
        self.he = he;
        let n_internal = mesh.n_internal_faces();
        for (patch, kind) in mesh.patches().iter().zip(&self.kinds) {
            for (i, f) in patch.faces().enumerate() {
                let k = f - n_internal;
                let cell_he = mesh.owner().get(f).and_then(|&c| self.he.get(c)).copied();
                let cell_t = mesh.owner().get(f).and_then(|&c| self.t.get(c)).copied();
                let psi = self.psi_b.get(k).copied().flatten().unwrap_or(0.0);
                let u = flow.u_b.get(k).copied().flatten().unwrap_or_default();
                let phi = flow.phi.get(f).copied().unwrap_or(0.0);
                match kind {
                    TKind::ZeroGradient => {
                        if let Some(v) = self.he_b.get_mut(k)
                            && v.is_some()
                        {
                            *v = cell_he;
                        }
                    }
                    // `Tw.evaluate()`: the temperature the flow gives; the
                    // energy of it follows in `correct`, which a condition that
                    // fixes the value takes from the temperature.
                    TKind::Total { .. }
                    | TKind::InletOutlet { .. }
                    | TKind::InletOutletTotal { .. } => {
                        let tw = kind.follow_flow(i, cell_t, psi, u, phi);
                        if let (Some(slot), Some(tw)) = (self.t_b.get_mut(k), tw) {
                            *slot = Some(tw);
                        }
                    }
                    TKind::Fixed | TKind::Empty => {}
                }
            }
        }
        self.correct(mesh, p, p_b)
    }

    /// The energy's conditions as an equation sees them, after the
    /// `updateCoeffs` of `fixedEnergy` (the energy of the fixed
    /// temperature) and `gradientEnergy` (the gradient that keeps the
    /// temperature's). Re-evaluates a zero-gradient temperature from its
    /// cell first, as `Tw.evaluate()` does.
    pub(crate) fn energy_boundary(
        &mut self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        p_b: &[Option<f64>],
        flow: &Flow<'_>,
    ) -> Boundary {
        let gas = self.gas;
        let n_internal = mesh.n_internal_faces();
        let mut conditions = Vec::with_capacity(self.kinds.len());
        for (patch, kind) in mesh.patches().iter().zip(&self.kinds) {
            let mut values = Vec::with_capacity(patch.size);
            let mut fractions = Vec::with_capacity(patch.size);
            for (i, f) in patch.faces().enumerate() {
                let k = f - n_internal;
                let cell = mesh.owner().get(f).and_then(|&c| self.t.get(c)).copied();
                let p = p_b.get(k).copied().flatten().unwrap_or(0.0);
                if *kind == TKind::ZeroGradient
                    && let Some(t) = self.t_b.get_mut(k)
                {
                    *t = cell;
                }
                let tw = self.t_b.get(k).copied().flatten().unwrap_or(0.0);
                match kind {
                    TKind::Fixed => {
                        let he = gas.he(p, tw);
                        if let Some(v) = self.he_b.get_mut(k) {
                            *v = Some(he);
                        }
                        values.push(he);
                    }
                    TKind::ZeroGradient => {
                        let dc = fv.delta_coeffs.get(f).copied().unwrap_or(0.0);
                        let sn_grad = dc * (tw - cell.unwrap_or(tw));
                        values.push(gas.cpv() * sn_grad + dc * (gas.he(p, tw) - gas.he(p, tw)));
                    }
                    TKind::Total { t0, gamma } => {
                        // `totalTemperature::updateCoeffs`, with the
                        // temperature evaluated first as the energy's own
                        // condition does.
                        let psi = self.psi_b.get(k).copied().flatten().unwrap_or(0.0);
                        let u = flow.u_b.get(k).copied().flatten().unwrap_or_default();
                        let phi = flow.phi.get(f).copied().unwrap_or(0.0);
                        let g_m1_by_g = (gamma - 1.0) / gamma;
                        let tw = t0.get(i).copied().unwrap_or(0.0)
                            / (1.0 + 0.5 * psi * g_m1_by_g * (1.0 - pos0(phi)) * u.dot(u));
                        if let Some(t) = self.t_b.get_mut(k) {
                            *t = Some(tw);
                        }
                        let he = gas.he(p, tw);
                        if let Some(v) = self.he_b.get_mut(k) {
                            *v = Some(he);
                        }
                        values.push(he);
                    }
                    TKind::InletOutlet { .. } | TKind::InletOutletTotal { .. } => {
                        // The fraction is 0 or 1, so that `mixedEnergy`'s
                        // reference gradient, `δ (he(Tw) − he(Tcell))`,
                        // vanishes wherever it is used.
                        let phi = flow.phi.get(f).copied().unwrap_or(0.0);
                        let fraction = 1.0 - pos0(phi);
                        let reference = match kind {
                            TKind::InletOutletTotal { t0, gamma } => {
                                let psi = self.psi_b.get(k).copied().flatten().unwrap_or(0.0);
                                let u = flow.u_b.get(k).copied().flatten().unwrap_or_default();
                                let g_m1_by_g = (gamma - 1.0) / gamma;
                                t0.get(i).copied().unwrap_or(0.0)
                                    / (1.0 + 0.5 * psi * g_m1_by_g * u.dot(u))
                            }
                            TKind::InletOutlet { inlet } => inlet.get(i).copied().unwrap_or(0.0),
                            _ => 0.0,
                        };
                        let tw = fraction * reference + (1.0 - fraction) * cell.unwrap_or(0.0);
                        if let Some(t) = self.t_b.get_mut(k) {
                            *t = Some(tw);
                        }
                        fractions.push(fraction);
                        values.push(gas.he(p, reference));
                    }
                    TKind::Empty => {}
                }
            }
            conditions.push(match kind {
                TKind::Fixed | TKind::Total { .. } => ScalarBc::FixedValue(values),
                TKind::ZeroGradient => ScalarBc::FixedGradient(values),
                TKind::InletOutlet { .. } | TKind::InletOutletTotal { .. } => ScalarBc::Mixed {
                    fraction: fractions,
                    ref_value: values,
                    ref_gradient: Vec::new(),
                },
                TKind::Empty => ScalarBc::Empty,
            });
        }
        Boundary { conditions }
    }

    /// `T` as OpenFOAM writes it: its conditions as read, the zero
    /// gradients without values.
    pub(crate) fn to_write(&self, mesh: &PolyMesh) -> ScalarField {
        let mut out = self.file.clone();
        out.internal = Data::NonUniform(self.t.clone());
        out.drop_zero_gradient_values();
        out.store_patch_values(mesh, &["totalTemperature", "inletOutlet"], &self.t_b);
        out
    }
}

/// A condition that mirrors the field across its patch: it only fits a symmetry patch.
pub(crate) fn is_symmetry_condition(kind: &str) -> bool {
    matches!(kind, "symmetry" | "symmetryPlane")
}

/// A patch of the mesh that is a symmetry plane.
pub(crate) fn is_symmetry_patch(kind: &PatchKind) -> bool {
    matches!(kind, &PatchKind::Symmetry | &PatchKind::SymmetryPlane)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sutherland_air_has_the_viscosity_and_conductivity_of_the_tables() {
        let gas = Gas {
            transport: Transport::Sutherland {
                a: 1.458_67e-6,
                ts: 110.56,
            },
            ..air(Energy::Internal)
        };
        // Air at one atmosphere: 1.716e-5 Pa s at 273.11 K, 2.29e-5 at 400 K, 2.70e-5 at 500 K.
        for (t, mu) in [(273.11, 1.716e-5), (400.0, 2.29e-5), (500.0, 2.70e-5)] {
            assert!((gas.mu(t) / mu - 1.0).abs() < 0.015, "{t} K: {}", gas.mu(t));
        }
        // And 0.0263 W/(m K) at 300 K, which the Eucken relation gives within 5 %.
        let k = gas.alphah(300.0) * 1005.0;
        assert!((k / 0.0263 - 1.0).abs() < 0.05, "{k}");
        assert!(!gas.inviscid());
    }

    fn air(energy: Energy) -> Gas {
        let rr = 1.0e3 * (N_A * K_B);
        Gas {
            energy,
            r: rr / 28.9,
            cp: 1005.0,
            transport: Transport::Constant {
                mu: 1.82e-5,
                r_pr: 1.0 / 0.71,
            },
        }
    }

    #[test]
    fn air_is_a_perfect_gas() {
        let gas = air(Energy::Internal);
        assert!((gas.r - 287.7).abs() < 0.1, "{}", gas.r);
        let rho = gas.rho(1.0e5, 300.0);
        assert!((rho - 1.1586).abs() < 1e-3, "{rho}");
        assert_eq!(gas.psi(1.0e5, 300.0) * 1.0e5, rho);
        assert!((gas.cp_by_cpv() - 1.4).abs() < 0.01);
        assert_eq!(air(Energy::Enthalpy).cp_by_cpv(), 1.0);
    }

    /// The Newton iteration recovers the temperature from either energy,
    /// from a start far off, and refuses a negative start.
    #[test]
    fn the_temperature_comes_back_from_the_energy() {
        for energy in [Energy::Internal, Energy::Enthalpy] {
            let gas = air(energy);
            let he = gas.he(1.2e5, 350.0);
            let t = gas.the(he, 1.2e5, 200.0).unwrap();
            assert!((t - 350.0).abs() < 1e-9, "{energy:?}: {t}");
        }
        assert!(air(Energy::Internal).the(1.0, 1.0e5, -1.0).is_err());
        assert!(air(Energy::Internal).the(f64::NAN, 1.0e5, 300.0).is_err());
        // An energy below absolute zero's is no temperature at all.
        assert!(air(Energy::Enthalpy).the(-1.0e3, 1.0e5, 300.0).is_err());
    }
}
