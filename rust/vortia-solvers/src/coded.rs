//! The app's own programmed boundary conditions: `codedFixedValue` and
//! `codedMixed` entries whose `code` is C++ that OpenFOAM compiles when the
//! case runs. The engine compiles nothing: it knows the three the nozzle case
//! writes (`prepare.py` of the nozzle example) by their `name`, takes their
//! constants from the `code`, and refuses a `code` that differs from the one
//! it knows, so an edited condition never runs as something else.
//!
//! The formulas are those of the code, evaluated where OpenFOAM would
//! evaluate them.

use vortia_core::Vec3;
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::Dictionary;
use vortia_fv::{Boundary, FvGeometry, ScalarBc, VectorBc, VectorBoundary};
use vortia_mesh::PolyMesh;

use crate::error::{Result, SolverError};

/// `reservoirCharacteristicVelocity` on U.
const RESERVOIR: &str = "
 const scalar gamma = @GAMMA@, gasR = @R@, totalT = @T0@;
 const auto& T = patch().lookupPatchField<volScalarField>(\"T\");
 const scalarField ti(T.patchInternalField());
 const vectorField ui(this->patchInternalField());
 const vectorField n(patch().nf());
 vectorField ub(ui);
 const scalar cstar = sqrt(2*gamma*gasR*totalT/(gamma+1));
 forAll(ub,i) {
  const scalar un = ui[i]&n[i];
  if (un <= 0) {
   const scalar ri = un+2*sqrt(gamma*gasR*max(ti[i],scalar(1)))/(gamma-1);
   const scalar disc = -2*(gamma-1)*sqr(ri)+4*(gamma+1)*gamma*gasR*totalT/(gamma-1);
   const scalar q = min(cstar,max(scalar(0),(-(gamma-1)*ri+sqrt(max(disc,scalar(0))))/(gamma+1)));
   ub[i] = -n[i]*q;
  }
 }
 operator==(ub);
";

/// `farFieldCharacteristicVelocity` on U: the reservoir where the gas comes in, and where it
/// leaves, the speed the pressure outside allows (a cell below that pressure is not emptied).
const FAR_FIELD: &str = "
 const scalar gamma = @GAMMA@, gasR = @R@, totalT = @T0@, pFar = @P@;
 const auto& T = patch().lookupPatchField<volScalarField>(\"T\");
 const auto& p = patch().lookupPatchField<volScalarField>(\"p\");
 const scalarField ti(T.patchInternalField());
 const scalarField pi(p.patchInternalField());
 const vectorField ui(this->patchInternalField());
 const vectorField n(patch().nf());
 vectorField ub(ui);
 const scalar cstar = sqrt(2*gamma*gasR*totalT/(gamma+1));
 forAll(ub,i) {
  const scalar c = sqrt(gamma*gasR*max(ti[i],scalar(1)));
  scalar un = ui[i]&n[i];
  if (un > 0) {
   const scalar rho = max(pi[i],scalar(1e-12))/(gasR*max(ti[i],scalar(1)));
   const scalar out = un+min(c,max(-2*c,(pi[i]-pFar)/(rho*c)));
   if (out > 0) { ub[i] = ui[i]+n[i]*(out-un); continue; }
   un = max(out,-c);
  }
  const scalar ri = un+2*c/(gamma-1);
  const scalar disc = -2*(gamma-1)*sqr(ri)+4*(gamma+1)*gamma*gasR*totalT/(gamma-1);
  const scalar q = min(cstar,max(scalar(0),(-(gamma-1)*ri+sqrt(max(disc,scalar(0))))/(gamma+1)));
  ub[i] = -n[i]*q;
 }
 operator==(ub);
";

/// `farFieldPressureVelocity` on U: as [`FAR_FIELD`] where the gas leaves; where it comes in,
/// the speed at which the pressure of the reservoir meets the pressure wave from the cell.
/// The cell's temperature does not enter through an entropy it does not share with the gas
/// outside: beside a hot cell, [`FAR_FIELD`] let nothing in.
const FAR_FIELD_PRESSURE: &str = "
 const scalar gamma = @GAMMA@, gasR = @R@, totalT = @T0@, pFar = @P@;
 const auto& T = patch().lookupPatchField<volScalarField>(\"T\");
 const auto& p = patch().lookupPatchField<volScalarField>(\"p\");
 const scalarField ti(T.patchInternalField());
 const scalarField pi(p.patchInternalField());
 const vectorField ui(this->patchInternalField());
 const vectorField n(patch().nf());
 vectorField ub(ui);
 const scalar cstar = sqrt(2*gamma*gasR*totalT/(gamma+1));
 const scalar cp = gamma*gasR/(gamma-1);
 forAll(ub,i) {
  const scalar c = sqrt(gamma*gasR*max(ti[i],scalar(1)));
  const scalar z = max(pi[i],scalar(1e-12))/(gasR*max(ti[i],scalar(1)))*c;
  const scalar un = ui[i]&n[i];
  const scalar out = un+min(c,max(-2*c,(pi[i]-pFar)/z));
  if (out > 0) { ub[i] = ui[i]+n[i]*(out-un); continue; }
  scalar lo = 0, hi = cstar;
  for (int k=0; k<60; ++k) {
   const scalar q = 0.5*(lo+hi);
   const scalar pb = pFar*pow(1-sqr(q)/(2*cp*totalT),gamma/(gamma-1));
   if (pb > pi[i]+z*(un+q)) { lo = q; } else { hi = q; }
  }
  ub[i] = -n[i]*0.5*(lo+hi);
 }
 operator==(ub);
";

/// `shockAwareOutletVelocity` on U, the pair of [`SHOCK_OUTLET`]: the cell's own where a
/// supersonic flow holds the pressure outside back, and [`FAR_FIELD_PRESSURE`] elsewhere. With
/// the cell's velocity at the face and the pressure outside, a cell below that pressure was
/// asked for gas as dense as the gas outside, the more so the emptier it was.
const SHOCK_VELOCITY: &str = "
 const scalar gamma = @GAMMA@, gasR = @R@, totalT = @T0@, pFar = @P@;
 const auto& T = patch().lookupPatchField<volScalarField>(\"T\");
 const auto& p = patch().lookupPatchField<volScalarField>(\"p\");
 const scalarField ti(T.patchInternalField());
 const scalarField pi(p.patchInternalField());
 const vectorField ui(this->patchInternalField());
 const vectorField n(patch().nf());
 vectorField ub(ui);
 const scalar cstar = sqrt(2*gamma*gasR*totalT/(gamma+1));
 const scalar cp = gamma*gasR/(gamma-1);
 forAll(ub,i) {
  const scalar c = sqrt(gamma*gasR*max(ti[i],scalar(1)));
  const scalar z = max(pi[i],scalar(1e-12))/(gasR*max(ti[i],scalar(1)))*c;
  const scalar un = ui[i]&n[i];
  const scalar m2 = sqr(un/c);
  if (un > 0 && m2 >= 1 && pi[i]*(1+2*gamma/(gamma+1)*(m2-1)) >= pFar) { continue; }
  const scalar out = un+min(c,max(-2*c,(pi[i]-pFar)/z));
  if (out > 0) { ub[i] = ui[i]+n[i]*(out-un); continue; }
  scalar lo = 0, hi = cstar;
  for (int k=0; k<60; ++k) {
   const scalar q = 0.5*(lo+hi);
   const scalar pb = pFar*pow(1-sqr(q)/(2*cp*totalT),gamma/(gamma-1));
   if (pb > pi[i]+z*(un+q)) { lo = q; } else { hi = q; }
  }
  ub[i] = -n[i]*0.5*(lo+hi);
 }
 operator==(ub);
";

/// `machAwarePressureOutlet` on p.
const PRESSURE_OUTLET: &str = "
 const auto& u = patch().lookupPatchField<volVectorField>(\"U\");
 const auto& t = patch().lookupPatchField<volScalarField>(\"T\");
 const vectorField n(patch().nf());
 this->refValue() = @P@;
 this->refGrad() = 0;
 forAll(this->valueFraction(),i)
 {
  const scalar c = sqrt(@GAMMA@*@R@*max(t[i],scalar(1)));
  this->valueFraction()[i] = ((u[i]&n[i]) >= c) ? 0 : 1;
 }
";

/// `shockAwarePressureOutlet` on p: as [`PRESSURE_OUTLET`], but a supersonic flow keeps its own
/// pressure only while a normal shock at its Mach number would reach the pressure outside.
/// Weaker than that, the pressure outside pushes its way in. Gas that comes in brings `pFar` as
/// its total pressure.
const SHOCK_OUTLET: &str = "
 const auto& u = patch().lookupPatchField<volVectorField>(\"U\");
 const auto& t = patch().lookupPatchField<volScalarField>(\"T\");
 const vectorField n(patch().nf());
 const scalarField pi(this->patchInternalField());
 const scalar gamma = @GAMMA@, gasR = @R@, pFar = @P@;
 this->refGrad() = 0;
 forAll(this->valueFraction(),i)
 {
  const scalar un = u[i]&n[i];
  const scalar m2 = sqr(un)/(gamma*gasR*max(t[i],scalar(1)));
  this->refValue()[i] = un < 0 ? pFar*pow(1+0.5*(gamma-1)*m2,-gamma/(gamma-1)) : pFar;
  const scalar shocked = pi[i]*(1+2*gamma/(gamma+1)*(m2-1));
  this->valueFraction()[i] = (un > 0 && m2 >= 1 && shocked >= pFar) ? 0 : 1;
 }
";

/// `viscosityRatioNuTilda` on nuTilda.
const VISCOSITY_RATIO: &str = "
 const auto& u = patch().lookupPatchField<volVectorField>(\"U\");
 const auto& rho = patch().lookupPatchField<volScalarField>(\"rho\");
 const vectorField n(patch().nf());
 this->refGrad() = 0;
 forAll(this->valueFraction(),i)
 {
  this->refValue()[i] = @CHI_MU@/max(rho[i],scalar(1e-12));
  this->valueFraction()[i] = ((u[i]&n[i]) <= 0) ? 1 : 0;
 }
";

/// The numbers `code` holds in place of the `@NAME@` of `template`, in
/// order of first appearance, or `None` where it differs in anything else
/// (runs of white space count as one space).
fn numbers(template: &str, code: &str) -> Option<Vec<(String, f64)>> {
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (template, code) = (squash(template), squash(code));
    let mut found: Vec<(String, f64)> = Vec::new();
    let mut rest = code.as_str();
    let mut parts = template.split('@');
    rest = rest.strip_prefix(parts.next()?)?;
    // Alternating: a name, then the literal text that follows it.
    while let Some(name) = parts.next() {
        let literal = parts.next()?;
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')))
            .unwrap_or(rest.len());
        let value: f64 = rest
            .get(..end)?
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())?;
        match found.iter().find(|(n, _)| n == name) {
            Some((_, v)) if *v != value => return None,
            Some(_) => {}
            None => found.push((name.to_string(), value)),
        }
        rest = rest.get(end..)?.strip_prefix(literal)?;
    }
    rest.is_empty().then_some(found)
}

/// `gamma`, the gas constant and the total temperature of the reservoir.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reservoir {
    gamma: f64,
    gas_r: f64,
    total_t: f64,
    /// The pressure outside, for `farFieldCharacteristicVelocity`: the gas that leaves does so
    /// at the speed that pressure allows.
    p_far: Option<f64>,
    /// `farFieldPressureVelocity`: the gas comes in at the speed that balances the pressures.
    by_pressure: bool,
    /// `shockAwareOutletVelocity`: a supersonic flow that holds `p_far` back keeps its velocity.
    by_shock: bool,
}

impl Reservoir {
    /// The velocity [`FAR_FIELD_PRESSURE`] gives a face with normal `n` beside a cell with
    /// velocity `ui`, pressure `pi`, temperature `ti` and speed of sound `c`.
    fn pressure_velocity(
        &self,
        p_far: f64,
        ui: Vec3,
        n: Vec3,
        (pi, ti, c): (f64, f64, f64),
    ) -> Vec3 {
        let (g, gas_r) = (self.gamma, self.gas_r);
        let z = pi.max(1.0e-12) / (gas_r * ti.max(1.0)) * c;
        let un = ui.dot(n);
        let out = un + clamp((pi - p_far) / z, -2.0 * c, c);
        if out > 0.0 {
            return ui + n * (out - un);
        }
        let cp = g * gas_r / (g - 1.0);
        let (mut lo, mut hi) = (0.0, (2.0 * g * gas_r * self.total_t / (g + 1.0)).sqrt());
        // The pressure of the gas that comes in falls with its speed and the wave's rises, so
        // they cross once; sixty halvings reach the last digit.
        for _ in 0..60 {
            let q = 0.5 * (lo + hi);
            let pb = p_far * (1.0 - q * q / (2.0 * cp * self.total_t)).powf(g / (g - 1.0));
            if pb > pi + z * (un + q) {
                lo = q;
            } else {
                hi = q;
            }
        }
        n * (-0.5 * (lo + hi))
    }
}

/// The outlet whose pressure is fixed unless the flow is supersonic.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PressureOutlet {
    p_far: f64,
    gamma: f64,
    gas_r: f64,
    /// `shockAwarePressureOutlet`: supersonic is not enough, a shock has to hold `p_far`.
    by_shock: bool,
}

impl PressureOutlet {
    /// Whether a flow leaving at `un`, with `t` on the face and `p` in the cell, keeps its own
    /// pressure.
    fn lets_go(&self, un: f64, t: f64, p: f64) -> bool {
        let c2 = self.gamma * self.gas_r * t.max(1.0);
        if !self.by_shock {
            return un >= c2.sqrt();
        }
        holds_back(un, c2, p, self.gamma, self.p_far)
    }

    /// The pressure outside, or what is left of it in the gas that comes in.
    fn outside(&self, un: f64, t: f64) -> f64 {
        if !self.by_shock || un >= 0.0 {
            return self.p_far;
        }
        let m2 = un * un / (self.gamma * self.gas_r * t.max(1.0));
        let g = self.gamma;
        self.p_far * (1.0 + 0.5 * (g - 1.0) * m2).powf(-g / (g - 1.0))
    }
}

/// Whether gas at `p` leaving at `un`, with `c2` its sound speed squared, is supersonic and a
/// normal shock would take it to `p_far` or above.
fn holds_back(un: f64, c2: f64, p: f64, gamma: f64, p_far: f64) -> bool {
    let m2 = un * un / c2;
    un > 0.0 && m2 >= 1.0 && p * (1.0 + 2.0 * gamma / (gamma + 1.0) * (m2 - 1.0)) >= p_far
}

/// What one programmed condition is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Program {
    Reservoir(Reservoir),
    PressureOutlet(PressureOutlet),
    /// `ν̃ = chi μ / ρ` where the flow comes in; the product `chi μ`.
    ViscosityRatio(f64),
}

/// The program a `codedFixedValue` or `codedMixed` entry holds, or an error
/// saying what is wrong with it.
pub(crate) fn read(settings: &Dictionary, what: &str) -> Result<Program> {
    let name = settings
        .word("name")
        .ok_or_else(|| SolverError::Setup(format!("{what} has no 'name'")))?;
    let code = settings
        .value("code")
        .and_then(|v| v.as_code())
        .ok_or_else(|| SolverError::Setup(format!("{what} has no 'code' block")))?;
    let known = |template: &str| numbers(template, code);
    let get =
        |found: &[(String, f64)], key: &str| found.iter().find(|(n, _)| n == key).map(|(_, v)| *v);
    let program = match name {
        "reservoirCharacteristicVelocity" => known(RESERVOIR).and_then(|f| {
            Some(Program::Reservoir(Reservoir {
                gamma: get(&f, "GAMMA")?,
                gas_r: get(&f, "R")?,
                total_t: get(&f, "T0")?,
                p_far: None,
                by_pressure: false,
                by_shock: false,
            }))
        }),
        "farFieldCharacteristicVelocity" => known(FAR_FIELD).and_then(|f| {
            Some(Program::Reservoir(Reservoir {
                gamma: get(&f, "GAMMA")?,
                gas_r: get(&f, "R")?,
                total_t: get(&f, "T0")?,
                p_far: Some(get(&f, "P")?),
                by_pressure: false,
                by_shock: false,
            }))
        }),
        "farFieldPressureVelocity" => known(FAR_FIELD_PRESSURE).and_then(|f| {
            Some(Program::Reservoir(Reservoir {
                gamma: get(&f, "GAMMA")?,
                gas_r: get(&f, "R")?,
                total_t: get(&f, "T0")?,
                p_far: Some(get(&f, "P")?),
                by_pressure: true,
                by_shock: false,
            }))
        }),
        "shockAwareOutletVelocity" => known(SHOCK_VELOCITY).and_then(|f| {
            Some(Program::Reservoir(Reservoir {
                gamma: get(&f, "GAMMA")?,
                gas_r: get(&f, "R")?,
                total_t: get(&f, "T0")?,
                p_far: Some(get(&f, "P")?),
                by_pressure: true,
                by_shock: true,
            }))
        }),
        "machAwarePressureOutlet" => known(PRESSURE_OUTLET).and_then(|f| {
            Some(Program::PressureOutlet(PressureOutlet {
                p_far: get(&f, "P")?,
                gamma: get(&f, "GAMMA")?,
                gas_r: get(&f, "R")?,
                by_shock: false,
            }))
        }),
        "shockAwarePressureOutlet" => known(SHOCK_OUTLET).and_then(|f| {
            Some(Program::PressureOutlet(PressureOutlet {
                p_far: get(&f, "P")?,
                gamma: get(&f, "GAMMA")?,
                gas_r: get(&f, "R")?,
                by_shock: true,
            }))
        }),
        "viscosityRatioNuTilda" => {
            known(VISCOSITY_RATIO).and_then(|f| Some(Program::ViscosityRatio(get(&f, "CHI_MU")?)))
        }
        other => {
            return Err(SolverError::Setup(format!(
                "{what}: the programmed condition '{other}' is not one the engine knows"
            )));
        }
    };
    let program = program.ok_or_else(|| {
        SolverError::Setup(format!(
            "{what}: the code of '{name}' differs from the one the engine runs; \
             regenerate the case"
        ))
    })?;
    let valid = match &program {
        Program::Reservoir(r) => {
            r.gamma > 1.0 && r.gas_r > 0.0 && r.total_t > 0.0 && r.p_far.is_none_or(|p| p > 0.0)
        }
        Program::PressureOutlet(o) => o.gamma > 1.0 && o.gas_r > 0.0 && o.p_far > 0.0,
        Program::ViscosityRatio(m) => *m >= 0.0,
    };
    if valid {
        Ok(program)
    } else {
        Err(SolverError::Setup(format!(
            "{what}: the constants of '{name}' are out of range"
        )))
    }
}

/// `min(hi, max(lo, x))` of the code, which gives `lo` for a NaN.
#[allow(clippy::manual_clamp)]
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    x.max(lo).min(hi)
}

/// The unit normal of a boundary face (zero on a degenerate one).
pub(crate) fn unit_normal(fv: &FvGeometry, f: usize) -> Vec3 {
    let sf = fv.geo.face_areas.get(f).copied().unwrap_or_default();
    let area = fv.mag_sf.get(f).copied().unwrap_or(0.0);
    if area > 0.0 { sf * (1.0 / area) } else { sf }
}

/// The programmed conditions of the pressure and the velocity.
#[derive(Default)]
pub(crate) struct Programmed {
    /// Patch index and program of each `machAwarePressureOutlet`.
    outlets: Vec<(usize, PressureOutlet)>,
    /// Patch index and program of each `reservoirCharacteristicVelocity`.
    reservoirs: Vec<(usize, Reservoir)>,
}

impl Programmed {
    pub(crate) fn read(p: &ScalarField, u: &VectorField, mesh: &PolyMesh) -> Result<Self> {
        let mut out = Self::default();
        for (i, patch) in mesh.patches().iter().enumerate() {
            if let Some(pf) = p.patch_field(patch)
                && pf.kind == "codedMixed"
            {
                match read(&pf.settings, &format!("p: codedMixed on '{}'", patch.name))? {
                    Program::PressureOutlet(o) => out.outlets.push((i, o)),
                    _ => {
                        return Err(SolverError::Setup(format!(
                            "p: '{}' is not a condition the pressure takes",
                            patch.name
                        )));
                    }
                }
            }
            if let Some(pf) = u.patch_field(patch)
                && pf.kind == "codedFixedValue"
            {
                match read(
                    &pf.settings,
                    &format!("U: codedFixedValue on '{}'", patch.name),
                )? {
                    Program::Reservoir(r) => out.reservoirs.push((i, r)),
                    _ => {
                        return Err(SolverError::Setup(format!(
                            "U: '{}' is not a condition the velocity takes",
                            patch.name
                        )));
                    }
                }
            }
        }
        Ok(out)
    }

    /// `p.correctBoundaryConditions()` of the outlets: the pressure outside,
    /// from the velocity and the temperature on the boundary, unless the flow
    /// leaves at the speed of sound or faster (and, for `shockAwarePressureOutlet`,
    /// with enough momentum in the cell's gas to hold the pressure outside).
    pub(crate) fn update_pressure(
        &self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        bc: &mut Boundary,
        u_b: &[Option<Vec3>],
        t_b: &[Option<f64>],
        p: &[f64],
    ) {
        let n_internal = mesh.n_internal_faces();
        for (index, program) in &self.outlets {
            let (
                Some(patch),
                Some(ScalarBc::Mixed {
                    fraction,
                    ref_value,
                    ..
                }),
            ) = (mesh.patches().get(*index), bc.conditions.get_mut(*index))
            else {
                continue;
            };
            for (i, f) in patch.faces().enumerate() {
                let k = f.saturating_sub(n_internal);
                let u = u_b.get(k).copied().flatten().unwrap_or_default();
                let t = t_b.get(k).copied().flatten().unwrap_or(0.0);
                let inside = mesh.owner().get(f).and_then(|&c| p.get(c)).copied();
                if let Some(w) = fraction.get_mut(i) {
                    *w = if program.lets_go(
                        u.dot(unit_normal(fv, f)),
                        t,
                        inside.unwrap_or(program.p_far),
                    ) {
                        0.0
                    } else {
                        1.0
                    };
                }
                if let Some(r) = ref_value.get_mut(i) {
                    *r = program.outside(u.dot(unit_normal(fv, f)), t);
                }
            }
        }
    }

    /// `U.correctBoundaryConditions()` of the reservoir faces: the outgoing
    /// Riemann invariant of the cell next to the face, and the speed that
    /// keeps the total temperature of the reservoir, where the flow comes in.
    pub(crate) fn update_velocity(
        &self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        bc: &mut VectorBoundary,
        (u, t, p): (&[Vec3], &[f64], &[f64]),
    ) {
        for (index, r) in &self.reservoirs {
            let (Some(patch), Some(VectorBc::FixedValue(values))) =
                (mesh.patches().get(*index), bc.conditions.get_mut(*index))
            else {
                continue;
            };
            let (g, gas_r) = (r.gamma, r.gas_r);
            let cstar = (2.0 * g * gas_r * r.total_t / (g + 1.0)).sqrt();
            for (i, f) in patch.faces().enumerate() {
                let Some(cell) = mesh.owner().get(f).copied() else {
                    continue;
                };
                let ui = u.get(cell).copied().unwrap_or_default();
                let ti = t.get(cell).copied().unwrap_or(1.0);
                let n = unit_normal(fv, f);
                let c = (g * gas_r * ti.max(1.0)).sqrt();
                if let (true, Some(p_far)) = (r.by_pressure, r.p_far) {
                    let pi = p.get(cell).copied().unwrap_or(p_far);
                    let keeps = r.by_shock && holds_back(ui.dot(n), c * c, pi, g, p_far);
                    if let Some(v) = values.get_mut(i) {
                        *v = if keeps {
                            ui
                        } else {
                            r.pressure_velocity(p_far, ui, n, (pi, ti, c))
                        };
                    }
                    continue;
                }
                let mut un = ui.dot(n);
                let mut leaving = None;
                if un > 0.0 {
                    match r.p_far {
                        None => leaving = Some(ui),
                        Some(p_far) => {
                            let pi = p.get(cell).copied().unwrap_or(p_far);
                            let rho = pi.max(1.0e-12) / (gas_r * ti.max(1.0));
                            let out = un + clamp((pi - p_far) / (rho * c), -2.0 * c, c);
                            if out > 0.0 {
                                leaving = Some(ui + n * (out - un));
                            } else {
                                un = out.max(-c);
                            }
                        }
                    }
                }
                let value = match leaving {
                    Some(v) => v,
                    None => {
                        let ri = un + 2.0 * c / (g - 1.0);
                        let disc = -2.0 * (g - 1.0) * ri * ri
                            + 4.0 * (g + 1.0) * g * gas_r * r.total_t / (g - 1.0);
                        let q = (-(g - 1.0) * ri + disc.max(0.0).sqrt()) / (g + 1.0);
                        n * -clamp(q, 0.0, cstar)
                    }
                };
                if let Some(v) = values.get_mut(i) {
                    *v = value;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(name: &str, code: &str) -> Dictionary {
        let src = format!("name {name}; code\n#{{\n{code}\n#}};");
        Dictionary::parse(
            &mut vortia_foamfile::Tokenizer::new(src.as_bytes()),
            false,
            0,
        )
        .unwrap()
    }

    fn filled(template: &str, pairs: &[(&str, &str)]) -> String {
        pairs.iter().fold(template.to_string(), |t, (k, v)| {
            t.replace(&format!("@{k}@"), v)
        })
    }

    #[test]
    fn the_three_programs_are_read_with_their_constants() {
        let code = filled(
            RESERVOIR,
            &[("GAMMA", "1.3"), ("R", "346.5"), ("T0", "300.0")],
        );
        let program = read(&settings("reservoirCharacteristicVelocity", &code), "U").unwrap();
        assert_eq!(
            program,
            Program::Reservoir(Reservoir {
                gamma: 1.3,
                gas_r: 346.5,
                total_t: 300.0,
                p_far: None,
                by_pressure: false,
                by_shock: false,
            })
        );
        let code = filled(
            PRESSURE_OUTLET,
            &[("P", "30000.0"), ("GAMMA", "1.3"), ("R", "346.5")],
        );
        let program = read(&settings("machAwarePressureOutlet", &code), "p").unwrap();
        assert_eq!(
            program,
            Program::PressureOutlet(PressureOutlet {
                p_far: 30000.0,
                gamma: 1.3,
                gas_r: 346.5,
                by_shock: false,
            })
        );
        let code = filled(VISCOSITY_RATIO, &[("CHI_MU", "0.0002155")]);
        let program = read(&settings("viscosityRatioNuTilda", &code), "nuTilda").unwrap();
        assert_eq!(program, Program::ViscosityRatio(0.0002155));
    }

    #[test]
    fn a_program_that_differs_or_is_unknown_is_refused() {
        // Another expression, a constant that is not a number, an unknown
        // name and a pressure that disagrees with itself.
        let edited = filled(
            PRESSURE_OUTLET,
            &[("P", "30000.0"), ("GAMMA", "1.3"), ("R", "346.5")],
        )
        .replace(">= c", "> c");
        let e = read(&settings("machAwarePressureOutlet", &edited), "p").unwrap_err();
        assert!(e.to_string().contains("differs"), "{e}");
        let code = filled(VISCOSITY_RATIO, &[("CHI_MU", "abc")]);
        assert!(read(&settings("viscosityRatioNuTilda", &code), "n").is_err());
        let e = read(&settings("somethingElse", "x"), "p").unwrap_err();
        assert!(e.to_string().contains("somethingElse"), "{e}");
        let code = filled(
            RESERVOIR,
            &[("GAMMA", "0.9"), ("R", "346.5"), ("T0", "300.0")],
        );
        let e = read(&settings("reservoirCharacteristicVelocity", &code), "U").unwrap_err();
        assert!(e.to_string().contains("out of range"), "{e}");
    }

    fn one_cell() -> (PolyMesh, FvGeometry) {
        let bounds = vortia_core::Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let mesh = vortia_mesh::blocks::structured_box(bounds, [1, 1, 1]).unwrap();
        let fv = FvGeometry::new(&mesh);
        (mesh, fv)
    }

    /// A cell at rest at the reservoir's total temperature gives the face no
    /// velocity: the Riemann invariant and the energy balance meet at zero.
    /// Flow leaving the domain is left as the cell has it, and the speed that
    /// comes in never passes the critical speed.
    #[test]
    fn the_reservoir_velocity_follows_the_characteristics() {
        let (mesh, fv) = one_cell();
        let (gamma, gas_r, total_t) = (1.3, 346.0, 300.0);
        let program = Programmed {
            outlets: Vec::new(),
            reservoirs: vec![(
                0,
                Reservoir {
                    gamma,
                    gas_r,
                    total_t,
                    p_far: None,
                    by_pressure: false,
                    by_shock: false,
                },
            )],
        };
        let mut bc = VectorBoundary {
            conditions: vec![VectorBc::FixedValue(vec![Vec3::default()]); 6],
            assignable: vec![false; 6],
            turning: Vec::new(),
        };
        let value = |bc: &VectorBoundary| match &bc.conditions[0] {
            VectorBc::FixedValue(v) => v[0],
            other => panic!("{other:?}"),
        };
        // Patch 0 is xMin: its outward normal is -x.
        program.update_velocity(
            &mesh,
            &fv,
            &mut bc,
            (&[Vec3::default()], &[total_t], &[3.0e4]),
        );
        assert!(value(&bc).norm() < 1e-9, "{:?}", value(&bc));
        // Leaving: the cell's own velocity.
        let leaving = Vec3::new(-40.0, 3.0, 0.0);
        program.update_velocity(&mesh, &fv, &mut bc, (&[leaving], &[total_t], &[3.0e4]));
        assert_eq!(value(&bc), leaving);
        // Coming in fast from a cold cell: along +x (against the normal), and
        // never above the critical speed.
        let cstar = (2.0 * gamma * gas_r * total_t / (gamma + 1.0)).sqrt();
        for (ux, t) in [(30.0, 250.0), (200.0, 150.0), (600.0, 100.0)] {
            program.update_velocity(
                &mesh,
                &fv,
                &mut bc,
                (&[Vec3::new(ux, 7.0, 0.0)], &[t], &[3.0e4]),
            );
            let v = value(&bc);
            assert!(
                v.x >= 0.0 && v.y == 0.0 && v.x <= cstar + 1e-9,
                "{v:?} {cstar}"
            );
        }
        // A middle value, checked against the formulas on their own.
        program.update_velocity(
            &mesh,
            &fv,
            &mut bc,
            (&[Vec3::new(50.0, 0.0, 0.0)], &[280.0], &[3.0e4]),
        );
        let ri = -50.0 + 2.0 * (gamma * gas_r * 280.0_f64).sqrt() / (gamma - 1.0);
        let disc = -2.0 * (gamma - 1.0) * ri * ri
            + 4.0 * (gamma + 1.0) * gamma * gas_r * total_t / (gamma - 1.0);
        let q = (-(gamma - 1.0) * ri + disc.sqrt()) / (gamma + 1.0);
        assert!(
            (value(&bc).x - q).abs() < 1e-9 * q.abs().max(1.0),
            "{} {q}",
            value(&bc).x
        );
    }

    /// The far field lets the gas out only as fast as the pressure outside allows: at that
    /// pressure the cell's own velocity, above it faster, below it slower, and far enough
    /// below it the gas comes back in as from the reservoir. The plain reservoir let a cell
    /// that was already below the pressure outside go on emptying.
    #[test]
    fn the_far_field_does_not_let_a_cell_below_the_outside_pressure_empty() {
        let (mesh, fv) = one_cell();
        let (gamma, gas_r, total_t, p_far) = (1.3, 346.0, 300.0, 3.0e4);
        let program = Programmed {
            outlets: Vec::new(),
            reservoirs: vec![(
                0,
                Reservoir {
                    gamma,
                    gas_r,
                    total_t,
                    p_far: Some(p_far),
                    by_pressure: false,
                    by_shock: false,
                },
            )],
        };
        let mut bc = VectorBoundary {
            conditions: vec![VectorBc::FixedValue(vec![Vec3::default()]); 6],
            assignable: vec![false; 6],
            turning: Vec::new(),
        };
        let value = |bc: &VectorBoundary| match &bc.conditions[0] {
            VectorBc::FixedValue(v) => v[0],
            other => panic!("{other:?}"),
        };
        // Patch 0 is xMin: leaving is along -x.
        let leaving = Vec3::new(-40.0, 3.0, 0.0);
        let mut at = |p: f64, t: f64| {
            program.update_velocity(&mesh, &fv, &mut bc, (&[leaving], &[t], &[p]));
            value(&bc)
        };
        assert_eq!(at(p_far, total_t), leaving);
        // 300 Pa above: faster out by dp / (rho c), the tangential part kept.
        let c = (gamma * gas_r * total_t).sqrt();
        let rho = (p_far + 300.0) / (gas_r * total_t);
        let faster = at(p_far + 300.0, total_t);
        assert!((faster.x + 40.0 + 300.0 / (rho * c)).abs() < 1e-9 && faster.y == 3.0);
        // 300 Pa below: slower, still out.
        let slower = at(p_far - 300.0, total_t);
        assert!(slower.x > -40.0 && slower.x < 0.0, "{slower:?}");
        // Nearly empty, as the cell the practice case lost: the gas comes in, along the
        // normal, no faster than the critical speed.
        let cstar = (2.0 * gamma * gas_r * total_t / (gamma + 1.0)).sqrt();
        let back = at(0.25, 250.0);
        assert!(
            back.x > 0.0 && back.x <= cstar + 1e-9 && back.y == 0.0,
            "{back:?}"
        );
        // Still gas at the reservoir state stays still.
        program.update_velocity(
            &mesh,
            &fv,
            &mut bc,
            (&[Vec3::default()], &[total_t], &[p_far]),
        );
        assert!(value(&bc).norm() < 1e-9);
    }

    /// Air at the far field's own temperature comes in beside a hot cell as it does beside a
    /// cold one: the face speed is the one that balances the pressures. The practice nozzle's
    /// exterior heated because every face beside gas a few degrees warmer was shut.
    #[test]
    fn the_far_field_lets_cold_gas_in_beside_a_hot_cell() {
        let (mesh, fv) = one_cell();
        let (gamma, gas_r, total_t, p_far) = (1.3, 346.0, 300.0, 4.0e4);
        let code = filled(
            FAR_FIELD_PRESSURE,
            &[
                ("GAMMA", "1.3"),
                ("R", "346.0"),
                ("T0", "300.0"),
                ("P", "40000.0"),
            ],
        );
        let Program::Reservoir(r) =
            read(&settings("farFieldPressureVelocity", &code), "U").unwrap()
        else {
            panic!("not a reservoir")
        };
        let run = |r: Reservoir, u: Vec3, t: f64, p: f64| {
            let program = Programmed {
                outlets: Vec::new(),
                reservoirs: vec![(0, r)],
            };
            let mut bc = VectorBoundary {
                conditions: vec![VectorBc::FixedValue(vec![Vec3::default()]); 6],
                assignable: vec![false; 6],
                turning: Vec::new(),
            };
            program.update_velocity(&mesh, &fv, &mut bc, (&[u], &[t], &[p]));
            match &bc.conditions[0] {
                VectorBc::FixedValue(v) => v[0],
                other => panic!("{other:?}"),
            }
        };
        // Patch 0 is xMin: +x comes in. A steady inflow at 10 m/s: the cell holds the pressure
        // the reservoir has at that speed, whatever its temperature.
        let cp = gamma * gas_r / (gamma - 1.0);
        let steady = p_far * (1.0_f64 - 100.0 / (2.0 * cp * total_t)).powf(gamma / (gamma - 1.0));
        let inward = Vec3::new(10.0, 0.0, 0.0);
        for t in [250.0, 300.0, 305.0, 378.0, 1500.0] {
            let v = run(r.clone(), inward, t, steady);
            assert!((v.x - 10.0).abs() < 1e-6 && v.y == 0.0, "{t} K: {v:?}");
        }
        // The older condition, which existing cases name, shuts the face at 305 K.
        let older = Reservoir {
            by_pressure: false,
            by_shock: false,
            ..r.clone()
        };
        assert_eq!(run(older, inward, 305.0, steady).norm(), 0.0);
        // Still gas stays still, warm or not; a cell under pressure lets gas out though it was
        // moving in; an empty one draws no more than the critical speed.
        assert!(run(r.clone(), Vec3::default(), 378.0, p_far).norm() < 1e-9);
        assert!(run(r.clone(), Vec3::new(1.0, 0.0, 0.0), 378.0, p_far + 1000.0).x < 0.0);
        let cstar = (2.0 * gamma * gas_r * total_t / (gamma + 1.0)).sqrt();
        let v = run(r.clone(), Vec3::default(), 250.0, 0.25);
        assert!(v.x > 0.9 * cstar && v.x <= cstar + 1e-9, "{v:?} {cstar}");
        // Out and in meet: no jump as the pressure passes the one that stops the flow.
        let (a, b) = (
            run(r.clone(), Vec3::default(), 350.0, p_far + 1e-3),
            run(r, Vec3::default(), 350.0, p_far - 1e-3),
        );
        assert!(
            (a.x - b.x).abs() < 1e-4 && a.x <= 0.0 && b.x >= 0.0,
            "{a:?} {b:?}"
        );
    }

    /// The far-field text is read with its four numbers, and refused with a pressure that
    /// is not one.
    #[test]
    fn the_far_field_program_is_read_with_its_pressure() {
        let read_with = |p: &str| {
            let code = filled(
                FAR_FIELD,
                &[("GAMMA", "1.3"), ("R", "346.0"), ("T0", "300.0"), ("P", p)],
            );
            read(&settings("farFieldCharacteristicVelocity", &code), "U")
        };
        assert_eq!(
            read_with("30000.0").unwrap(),
            Program::Reservoir(Reservoir {
                gamma: 1.3,
                gas_r: 346.0,
                total_t: 300.0,
                p_far: Some(30000.0),
                by_pressure: false,
                by_shock: false,
            })
        );
        assert!(read_with("0.0").is_err());
    }

    /// The outlet takes its pressure from outside unless the flow leaves at
    /// the speed of sound or faster.
    #[test]
    fn the_pressure_outlet_lets_go_of_the_pressure_when_the_flow_is_sonic() {
        let (mesh, fv) = one_cell();
        let program = Programmed {
            outlets: vec![(
                1,
                PressureOutlet {
                    p_far: 30000.0,
                    gamma: 1.3,
                    gas_r: 346.0,
                    by_shock: false,
                },
            )],
            reservoirs: Vec::new(),
        };
        let mut bc = Boundary {
            conditions: vec![ScalarBc::ZeroGradient; 6],
        };
        bc.conditions[1] = ScalarBc::Mixed {
            fraction: vec![1.0],
            ref_value: vec![0.0],
            ref_gradient: Vec::new(),
        };
        let c = (1.3_f64 * 346.0 * 300.0).sqrt();
        // A box of one cell has no internal faces, so the boundary faces
        // are in patch order and xMax, with its normal along +x, is the second.
        let mut u_b = vec![Some(Vec3::default()); 6];
        let mut t_b = vec![Some(300.0); 6];
        for (speed, want) in [(0.5 * c, 1.0), (1.01 * c, 0.0), (c, 0.0)] {
            u_b[1] = Some(Vec3::new(speed, 0.0, 0.0));
            program.update_pressure(&mesh, &fv, &mut bc, &u_b, &t_b, &[30000.0]);
            let ScalarBc::Mixed {
                fraction,
                ref_value,
                ..
            } = &bc.conditions[1]
            else {
                panic!("not mixed");
            };
            assert_eq!((fraction[0], ref_value[0]), (want, 30000.0), "{speed}");
        }
        // The temperature is floored at 1 K, as in the code.
        t_b[1] = Some(-5.0);
        u_b[1] = Some(Vec3::new(30.0, 0.0, 0.0));
        program.update_pressure(&mesh, &fv, &mut bc, &u_b, &t_b, &[30000.0]);
        assert_eq!(
            bc.conditions[1],
            ScalarBc::Mixed {
                fraction: vec![0.0],
                ref_value: vec![30000.0],
                ref_gradient: Vec::new(),
            }
        );
    }

    /// A supersonic flow holds back the pressure outside only as far as a normal shock could:
    /// 4.39 times its own pressure at Mach 2 with this gas. An emptied, cold cell cannot, and gas comes back.
    #[test]
    fn an_emptied_cell_beside_the_outlet_feels_the_pressure_outside() {
        let code = filled(
            SHOCK_OUTLET,
            &[("GAMMA", "1.3"), ("R", "346.0"), ("P", "40000.0")],
        );
        let Program::PressureOutlet(outlet) =
            read(&settings("shockAwarePressureOutlet", &code), "p").unwrap()
        else {
            panic!("not an outlet");
        };
        let c = |t: f64| (1.3 * 346.0 * t).sqrt();
        // At Mach 2 the shock multiplies the pressure by 1 + 2.6/2.3 * 3 = 4.3913.
        let limit = 40000.0 / (1.0 + 2.6 / 2.3 * 3.0);
        assert!(outlet.lets_go(2.0 * c(300.0), 300.0, 1.001 * limit));
        assert!(!outlet.lets_go(2.0 * c(300.0), 300.0, 0.999 * limit));
        assert!(!outlet.lets_go(0.9 * c(300.0), 300.0, 60000.0));
        assert!(!outlet.lets_go(-2.0 * c(300.0), 300.0, 60000.0));
        // The cell of the nozzle practice that emptied: next to no gas, and near 0 K.
        assert!(!outlet.lets_go(900.0, 1.0e-6, 4.0e-6));
        let old = PressureOutlet {
            by_shock: false,
            ..outlet
        };
        assert!(old.lets_go(900.0, 1.0e-6, 4.0e-6));
        // What comes in keeps the pressure outside as its total pressure.
        assert_eq!(outlet.outside(10.0, 300.0), 40000.0);
        let total = outlet.outside(-c(300.0), 300.0) * 1.15_f64.powf(1.3 / 0.3);
        assert!((total / 40000.0 - 1.0).abs() < 1e-12);
    }

    /// The cell of the nozzle practice as it emptied: 500 m/s, 670 K and a tenth of the pressure
    /// outside. Its gas used to leave at its own speed with the density of the gas outside.
    #[test]
    fn the_outlet_turns_back_the_flow_of_a_cell_below_the_pressure_outside() {
        let (mesh, fv) = one_cell();
        let code = filled(
            SHOCK_VELOCITY,
            &[
                ("GAMMA", "1.3"),
                ("R", "346.0"),
                ("T0", "300.0"),
                ("P", "40000.0"),
            ],
        );
        let Program::Reservoir(outlet) =
            read(&settings("shockAwareOutletVelocity", &code), "U").unwrap()
        else {
            panic!("not a velocity");
        };
        let program = Programmed {
            outlets: Vec::new(),
            reservoirs: vec![(1, outlet)],
        };
        let speed = |u: f64, t: f64, p: f64| {
            let mut bc = VectorBoundary {
                conditions: vec![VectorBc::ZeroGradient; 6],
                assignable: vec![false; 6],
                turning: Vec::new(),
            };
            bc.conditions[1] = VectorBc::FixedValue(vec![Vec3::default()]);
            let u = [Vec3::new(u, 0.0, 0.0)];
            program.update_velocity(&mesh, &fv, &mut bc, (&u, &[t], &[p]));
            let VectorBc::FixedValue(v) = &bc.conditions[1] else {
                panic!("not fixed");
            };
            v[0].x
        };
        assert!(speed(500.0, 670.0, 4000.0) < 0.0);
        // At the pressure outside the flow leaves as it is, and so does a jet a shock could hold.
        assert!((speed(500.0, 670.0, 40000.0) - 500.0).abs() < 1e-9);
        assert_eq!(speed(1500.0, 670.0, 20000.0), 1500.0);
    }

    /// The nozzle example writes the code itself; what it writes is what the
    /// templates match, whatever the white space.
    #[test]
    fn the_code_the_nozzle_example_writes_is_the_code_the_engine_knows() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/nozzle-video-2026/prepare.py");
        let text = std::fs::read_to_string(source).unwrap();
        let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = squash(&text);
        for template in [RESERVOIR, PRESSURE_OUTLET, VISCOSITY_RATIO] {
            // Each template's body, as the Python source holds it: with the
            // quotes it escapes and the placeholders it replaces.
            let body = squash(template);
            assert!(text.contains(&body), "prepare.py no longer holds: {body}");
        }
    }
}
