//! The standard k-ε model with wall functions, as `simpleFoam` runs it.
//!
//! Derived from OpenFOAM v1912's `kEpsilon` (OpenFOAM, GPL-3.0-or-later),
//! each step in OpenFOAM's order and with its arithmetic:
//!
//! 1. `G = ν_t (∇U && dev(twoSymm(∇U)))` in every cell;
//! 2. the ε wall function replaces ε and `G` in the cells beside walls;
//! 3. the ε equation, relaxed, with those cells fixed, solved and bounded;
//! 4. the k equation, relaxed, solved and bounded;
//! 5. `ν_t = Cμ k²/ε`, and on the walls from the log law.
//!
//! The realizable model runs through the same steps, with its own `Cμ` in each cell and its own
//! ε equation ([`crate::realizable`]). OpenFOAM calls it `realizableKE`, and so do its files.

use vortia_core::Vec3;
use vortia_foamfile::Dictionary;
use vortia_fv::limited::GradScheme;
use vortia_fv::ops::surface_integrate;
use vortia_fv::stress::{grad, production};
use vortia_fv::vector::VectorBoundary;
use vortia_fv::{FvGeometry, Performance};
use vortia_mesh::PolyMesh;

use crate::case::{Case, KINEMATIC_DIFFUSIVITY, KINEMATIC_PRESSURE};
use crate::error::{Result, SolverError};
use crate::ico::switch_or;
use crate::rans::{
    EquationSetup, InletSource, Kind, LogLaw, ModelField, bound, correct_nut_walls,
    face_diffusivity, mixed, near_wall, pow025, rhs, solve, transport, wall_function,
};
use crate::realizable::{Realizable, Strain};

/// `[0 2 -3 0 0 0 0]`.
const DISSIPATION: [i32; 7] = [0, 2, -3, 0, 0, 0, 0];

/// The model's coefficients, `kEpsilonCoeffs` over OpenFOAM's defaults.
#[derive(Debug, Clone, Copy)]
struct Coeffs {
    cmu: f64,
    c1: f64,
    c2: f64,
    c3: f64,
    sigmak: f64,
    sigma_eps: f64,
}

/// Which of the k-ε models a run has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    Standard,
    Realizable,
}

impl Variant {
    /// The name case files give it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Standard => "kEpsilon",
            Self::Realizable => "realizableKE",
        }
    }
}

impl Coeffs {
    fn read(d: Option<&Dictionary>, variant: Variant) -> Self {
        // The realizable model has no use for C1 and C3; its Cμ is that of the walls and inlets.
        let (c2, sigma_eps) = match variant {
            Variant::Standard => (1.92, 1.3),
            Variant::Realizable => (1.9, 1.2),
        };
        let get = |k: &str, def: f64| d.and_then(|d| d.scalar(k)).unwrap_or(def);
        Self {
            cmu: get("Cmu", 0.09),
            c1: get("C1", 1.44),
            c2: get("C2", c2),
            c3: get("C3", 0.0),
            sigmak: get("sigmak", 1.0),
            sigma_eps: get("sigmaEps", sigma_eps),
        }
    }
}

/// The k-ε model of a run: its fields and how it solves them.
pub(crate) struct KEpsilon {
    coeffs: Coeffs,
    /// The realizable model, with what the velocity gives it in each cell.
    realizable: Option<(Realizable, Vec<Strain>)>,
    nu: f64,
    k: ModelField,
    epsilon: ModelField,
    nut: ModelField,
    /// The distance to the wall of each face of each wall-function patch.
    y: Vec<Vec<f64>>,
    u_grad: GradScheme,
    k_eqn: EquationSetup,
    epsilon_eqn: EquationSetup,
}

impl KEpsilon {
    /// Reads k, ε and ν_t from `dir` and sets ν_t as OpenFOAM's `validate`
    /// does before the first iteration.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read(
        case: &Case,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        dir: &std::path::Path,
        (variant, coeffs): (Variant, Option<&Dictionary>),
        nu: f64,
        [relax_k, relax_epsilon]: [Option<f64>; 2],
        (u_bc, u): (&VectorBoundary, &[Vec3]),
    ) -> Result<Self> {
        let k = read_k(mesh, dir)?;
        let epsilon = ModelField::read(mesh, dir, "epsilon", DISSIPATION, |pf| {
            match pf.kind.as_str() {
                "fixedValue" => Some(Kind::Fixed(Vec::new())),
                "zeroGradient" => Some(Kind::ZeroGradient),
                "inletOutlet" => Some(mixed(InletSource::Value)),
                "turbulentMixingLengthDissipationRateInlet" => {
                    if pf.settings.word("k").is_some_and(|k| k != "k")
                        || pf.settings.word("phi").is_some_and(|p| p != "phi")
                    {
                        return None;
                    }
                    let length = pf.settings.scalar("mixingLength")?;
                    (length.is_finite() && length > 0.0)
                        .then(|| mixed(InletSource::DissipationLength(length)))
                }
                "epsilonWallFunction" => switch_or(&pf.settings, "lowReCorrection", false, "")
                    .ok()
                    .map(Kind::EpsilonWall),
                _ => None,
            }
        })?;
        let nut = read_nut(mesh, dir, &epsilon, "epsilonWallFunction")?;
        let u_grad = case.grad_scheme("grad(U)")?;
        let realizable = (variant == Variant::Realizable).then(|| {
            let (grad_u, _) = grad(u_grad, mesh, fv, u_bc, u);
            let strains = grad_u.iter().map(Strain::of).collect();
            (Realizable::read(coeffs), strains)
        });
        let mut model = Self {
            coeffs: Coeffs::read(coeffs, variant),
            realizable,
            nu,
            k,
            epsilon,
            y: near_wall(mesh, fv, &nut)?,
            u_grad,
            nut,
            k_eqn: EquationSetup::read(case, "k", "DkEff", relax_k)?,
            epsilon_eqn: EquationSetup::read(case, "epsilon", "DepsilonEff", relax_epsilon)?,
        };
        let mut sink = |_: &str| {};
        bound(mesh, fv, "k", &mut model.k, &mut sink);
        bound(mesh, fv, "epsilon", &mut model.epsilon, &mut sink);
        model.correct_nut(mesh);
        Ok(model)
    }

    /// The two transport equations with their fields.
    pub(crate) fn equations(&mut self) -> [(&'static str, &mut EquationSetup, &ModelField); 2] {
        [
            ("epsilon", &mut self.epsilon_eqn, &self.epsilon),
            ("k", &mut self.k_eqn, &self.k),
        ]
    }

    pub(crate) fn nut(&self) -> &ModelField {
        &self.nut
    }

    /// k, and the distances to the wall that the wall functions use.
    pub(crate) fn near_walls(&self) -> (&[f64], &[Vec<f64>]) {
        (&self.k.cells, &self.y)
    }

    pub(crate) fn nu(&self) -> f64 {
        self.nu
    }

    pub(crate) fn fields(&self) -> [&ModelField; 3] {
        [&self.k, &self.epsilon, &self.nut]
    }

    /// `ν_t/σ + ν` linearly on every face.
    fn diffusivity(&self, mesh: &PolyMesh, fv: &FvGeometry, sigma: f64) -> Vec<f64> {
        let cells: Vec<f64> = self
            .nut
            .cells
            .iter()
            .map(|&t| t / sigma + self.nu)
            .collect();
        let boundary: Vec<Option<f64>> = self
            .nut
            .faces
            .iter()
            .map(|t| t.map(|t| t / sigma + self.nu))
            .collect();
        face_diffusivity(mesh, fv, &cells, &boundary)
    }

    /// `Cμ` of cell `cell` for these k and ε.
    fn cmu(&self, cell: usize, k: f64, e: f64) -> f64 {
        match &self.realizable {
            Some((model, strains)) => {
                model.cmu(strains.get(cell).copied().unwrap_or_default(), k, e)
            }
            None => self.coeffs.cmu,
        }
    }

    /// `ν_t = Cμ k²/ε` in the cells and on calculated patches, and the log
    /// law on wall patches.
    fn correct_nut(&mut self, mesh: &PolyMesh) {
        let nut = |cell: usize, k: f64, e: f64| (self.cmu(cell, k, e) * (k * k)) / e;
        let cells: Vec<f64> = (self.k.cells.iter().zip(&self.epsilon.cells).enumerate())
            .map(|(cell, (&k, &e))| nut(cell, k, e))
            .collect();
        // A face of a calculated patch has the strain of the cell behind it.
        let n_internal = mesh.n_internal_faces();
        let faces: Vec<Option<f64>> = (self.k.faces.iter().zip(&self.epsilon.faces).enumerate())
            .map(|(b, (&k, &e))| {
                let cell = mesh.owner().get(n_internal + b).copied()?;
                Some(nut(cell, k?, e?))
            })
            .collect();
        self.nut.cells = cells;
        calculated_faces(mesh, &mut self.nut, |b| faces.get(b).copied().flatten());
        let nu = self.nu;
        correct_nut_walls(mesh, &mut self.nut, &self.k.cells, &self.y, |_| nu);
    }

    /// What feeds ε, what the divergence takes and what destroys it, the last two per unit of ε:
    /// `C1 GbyNu Cμ k` and `C2 ε/k`, or `C1 S ε` and `C2 ε/(k + √(ν ε))` in the realizable model.
    fn dissipation_sources(
        &self,
        g_by_nu: &[f64],
        div_u: &[f64],
    ) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let c = self.coeffs;
        let cells = || self.k.cells.iter().zip(&self.epsilon.cells);
        if let Some((_, strains)) = &self.realizable {
            return (
                (cells().zip(strains))
                    .map(|((&k, &e), &strain)| Realizable::growth(strain, k, e) * e)
                    .collect(),
                vec![0.0; div_u.len()],
                cells()
                    .map(|(&k, &e)| (c.c2 * e) / (k + (self.nu * e).sqrt()))
                    .collect(),
            );
        }
        (
            (g_by_nu.iter().zip(&self.k.cells))
                .map(|(&p, &k)| ((c.c1 * p) * c.cmu) * k)
                .collect(),
            (div_u.iter())
                .map(|&d| ((2.0 / 3.0) * c.c1 - c.c3) * d)
                .collect(),
            cells().map(|(&k, &e)| (c.c2 * e) / k).collect(),
        )
    }

    /// One `turbulence->correct()`: the ε and k equations, then ν_t. Logs
    /// each solve and returns it.
    pub(crate) fn correct(
        &mut self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        u: &[Vec3],
        u_bc: &VectorBoundary,
        phi: &[f64],
        log: &mut dyn FnMut(&str),
    ) -> Result<Vec<(String, Performance)>> {
        let c = self.coeffs;
        let div_u = surface_integrate(mesh, fv, phi);
        let (grad_u, _) = grad(self.u_grad, mesh, fv, u_bc, u);
        let g_by_nu: Vec<f64> = grad_u.iter().map(production).collect();
        let mut g: Vec<f64> = self
            .nut
            .cells
            .iter()
            .zip(&g_by_nu)
            .map(|(&t, &p)| t * p)
            .collect();

        if let Some((_, strains)) = &mut self.realizable {
            *strains = grad_u.iter().map(Strain::of).collect();
        }

        let u_b = u_bc.face_values(mesh, u);
        self.epsilon
            .update_inlets(mesh, phi, &u_b, Some(&self.k.faces), c.cmu);
        let wall_cells = wall_function(
            mesh,
            fv,
            &mut self.epsilon,
            &self.nut,
            &self.k.cells,
            &self.y,
            |_| self.nu,
            (u, u_bc),
            &mut g,
            epsilon_wall,
        );

        // ε: (div − laplacian) − (Su − SuSp − Sp).
        let gamma = self.diffusivity(mesh, fv, c.sigma_eps);
        let mut eps_eqn = transport(mesh, fv, &self.epsilon, &self.epsilon_eqn, phi, &gamma)?;
        self.epsilon_eqn.add_ddt(&mut eps_eqn, fv);
        let (su, susp, sp) = self.dissipation_sources(&g_by_nu, &div_u);
        eps_eqn.sub(&rhs(mesh, fv, &su, &susp, &sp, &self.epsilon.cells));
        let mut solves = vec![solve(
            mesh,
            eps_eqn,
            &mut self.epsilon,
            &self.epsilon_eqn,
            &wall_cells,
            "epsilon",
            log,
        )?];
        bound(mesh, fv, "epsilon", &mut self.epsilon, log);

        // k: (div − laplacian) − (G − SuSp − Sp).
        self.k.update_inlets(mesh, phi, &u_b, None, c.cmu);
        let gamma = self.diffusivity(mesh, fv, c.sigmak);
        let mut k_eqn = transport(mesh, fv, &self.k, &self.k_eqn, phi, &gamma)?;
        self.k_eqn.add_ddt(&mut k_eqn, fv);
        let susp: Vec<f64> = div_u.iter().map(|&d| (2.0 / 3.0) * d).collect();
        let sp: Vec<f64> = self
            .epsilon
            .cells
            .iter()
            .zip(&self.k.cells)
            .map(|(&e, &k)| e / k)
            .collect();
        k_eqn.sub(&rhs(mesh, fv, &g, &susp, &sp, &self.k.cells));
        solves.push(solve(mesh, k_eqn, &mut self.k, &self.k_eqn, &[], "k", log)?);
        bound(mesh, fv, "k", &mut self.k, log);

        self.correct_nut(mesh);
        Ok(solves)
    }
}

/// `epsilonWallFunction`'s ε and production for one wall face.
fn epsilon_wall(kind: &Kind, law: &LogLaw, f: &crate::rans::WallFace) -> (f64, f64) {
    let low_re = matches!(kind, Kind::EpsilonWall(true));
    let cmu25 = pow025(law.cmu);
    let cmu75 = law.cmu.powf(0.75);
    let y_plus = ((cmu25 * f.y) * f.k.sqrt()) / f.nuw;
    if low_re && y_plus < law.y_plus_lam {
        (((f.w * 2.0) * f.k) * f.nuw / (f.y * f.y), 0.0)
    } else {
        (
            ((f.w * cmu75) * f.k.powf(1.5)) / (law.kappa * f.y),
            ((((f.w * (f.nutw + f.nuw)) * f.mag_grad_uw) * cmu25) * f.k.sqrt()) / (law.kappa * f.y),
        )
    }
}

/// Reads k: fixed, zero-gradient or `kqRWallFunction` on each patch.
pub(crate) fn read_k(mesh: &PolyMesh, dir: &std::path::Path) -> Result<ModelField> {
    ModelField::read(mesh, dir, "k", KINEMATIC_PRESSURE, |pf| {
        match pf.kind.as_str() {
            "fixedValue" => Some(Kind::Fixed(Vec::new())),
            "zeroGradient" | "kqRWallFunction" => Some(Kind::ZeroGradient),
            "inletOutlet" => Some(mixed(InletSource::Value)),
            "turbulentIntensityKineticEnergyInlet" => {
                if pf.settings.word("U").is_some_and(|u| u != "U")
                    || pf.settings.word("phi").is_some_and(|p| p != "phi")
                {
                    return None;
                }
                Some(mixed(InletSource::Intensity(
                    pf.settings.scalar("intensity")?,
                )))
            }
            _ => None,
        }
    })
}

/// Reads ν_t, calculated or `nutkWallFunction` on each patch, and checks
/// that each patch with `wall_function` in `second` has a ν_t wall function.
pub(crate) fn read_nut(
    mesh: &PolyMesh,
    dir: &std::path::Path,
    second: &ModelField,
    wall_function: &str,
) -> Result<ModelField> {
    let nut = ModelField::read(mesh, dir, "nut", KINEMATIC_DIFFUSIVITY, |pf| {
        match pf.kind.as_str() {
            "calculated" => Some(Kind::Calculated),
            "nutkWallFunction" => Some(Kind::NutWall(LogLaw::read(&pf.settings))),
            _ => None,
        }
    })?;
    for (patch, (sk, nk)) in mesh
        .patches()
        .iter()
        .zip(second.kinds.iter().zip(&nut.kinds))
    {
        if matches!(sk, Kind::EpsilonWall(_) | Kind::OmegaWall { .. })
            && !matches!(nk, Kind::NutWall(_))
        {
            return Err(SolverError::Setup(format!(
                "{wall_function} on '{}' needs a nut wall function there",
                patch.name
            )));
        }
    }
    Ok(nut)
}

/// Sets ν_t on each face of a calculated patch to `value` of its boundary
/// face index.
pub(crate) fn calculated_faces(
    mesh: &PolyMesh,
    nut: &mut ModelField,
    value: impl Fn(usize) -> Option<f64>,
) {
    let n_internal = mesh.n_internal_faces();
    for (patch, kind) in mesh.patches().iter().zip(&nut.kinds) {
        if *kind != Kind::Calculated {
            continue;
        }
        for f in patch.faces() {
            let b = f - n_internal;
            if let Some(v) = nut.faces.get_mut(b) {
                *v = value(b);
            }
        }
    }
}
