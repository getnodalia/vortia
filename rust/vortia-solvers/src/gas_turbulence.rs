// SPDX-License-Identifier: GPL-3.0-or-later
//! The turbulence of a gas: the k-ω SST model with the thermal diffusivity it gives the energy
//! equation, and the choice of model `vortiaCentralFoam` marches with.

use vortia_core::Vec3;
use vortia_foamfile::Dictionary;
use vortia_fv::FvGeometry;
use vortia_fv::vector::VectorBoundary;
use vortia_mesh::PolyMesh;

use crate::case::Case;
use crate::error::Result;
use crate::komegasst::{KOmegaSst, LocalStep, Medium};
use crate::rans::{Kind, ModelField};
use crate::spalart::{Gas, SpalartAllmaras};

type WithBoundary = (Vec<f64>, Vec<Option<f64>>);

/// The k-ω SST model of a gas and the turbulent thermal
/// diffusivity `αt = ρ ν_t / Prt` it gives the energy equation.
pub(crate) struct GasSst {
    pub(crate) model: KOmegaSst,
    pub(crate) alphat: ModelField,
    /// `Prt` of the cells and of the faces that follow `ν_t`.
    prt: f64,
}

/// `[1 -1 -1 0 0 0 0]`.
const DYNAMIC_DIFFUSIVITY: [i32; 7] = [1, -1, -1, 0, 0, 0, 0];

impl GasSst {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read(
        case: &Case,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        dir: &std::path::Path,
        coeffs: Option<&Dictionary>,
        (rho, rho_b): (&[f64], &[Option<f64>]),
        (mu, mu_b): (&[f64], &[Option<f64>]),
        flow: (&VectorBoundary, &[Vec3], &[usize]),
        relaxation: [Option<f64>; 2],
    ) -> Result<Self> {
        let model = KOmegaSst::read(
            case,
            mesh,
            fv,
            dir,
            coeffs,
            Medium::Gas {
                rho,
                rho_b,
                mu,
                mu_b,
            },
            relaxation,
            flow,
        )?;
        let alphat = ModelField::read(mesh, dir, "alphat", DYNAMIC_DIFFUSIVITY, |pf| {
            match pf.kind.as_str() {
                "calculated" => Some(Kind::Calculated),
                "compressible::alphatWallFunction" => Some(Kind::AlphatWall {
                    prt: pf.settings.scalar("Prt").unwrap_or(0.85),
                }),
                _ => None,
            }
        })?;
        let mut ras = Self {
            model,
            alphat,
            prt: coeffs.and_then(|d| d.scalar("Prt")).unwrap_or(1.0),
        };
        ras.correct_alphat(mesh, rho, rho_b);
        Ok(ras)
    }

    /// `alphat = ρ ν_t / Prt`, on the walls with their own `Prt`.
    pub(crate) fn correct_alphat(&mut self, mesh: &PolyMesh, rho: &[f64], rho_b: &[Option<f64>]) {
        let nut = self.model.nut();
        for ((a, &r), &t) in self.alphat.cells.iter_mut().zip(rho).zip(&nut.cells) {
            *a = (r * t) / self.prt;
        }
        let n_internal = mesh.n_internal_faces();
        for (patch, kind) in mesh.patches().iter().zip(&self.alphat.kinds) {
            let prt = match kind {
                Kind::Calculated => self.prt,
                Kind::AlphatWall { prt } => *prt,
                _ => continue,
            };
            for f in patch.faces() {
                let b = f - n_internal;
                let value = rho_b
                    .get(b)
                    .copied()
                    .flatten()
                    .zip(nut.faces.get(b).copied().flatten())
                    .map(|(r, t)| (r * t) / prt);
                if let Some(v) = self.alphat.faces.get_mut(b) {
                    *v = value;
                }
            }
        }
        self.alphat.follow_cells(mesh);
    }
}

/// The turbulence model a density-based run marches with the flow.
pub(crate) enum Turbulence {
    SpalartAllmaras(Box<SpalartAllmaras>),
    KOmegaSst(Box<GasSst>),
}

fn medium<'a>(gas: &Gas<'a>) -> Medium<'a> {
    Medium::Gas {
        rho: gas.rho,
        rho_b: gas.rho_b,
        mu: gas.mu,
        mu_b: gas.mu_b,
    }
}

impl Turbulence {
    /// What the model does before the first step. The k-ω SST model has done it as it was read.
    pub(crate) fn start(
        &mut self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        flow: (&[Vec3], &VectorBoundary),
        u_b: &[Option<Vec3>],
        gas: &Gas,
    ) {
        if let Self::SpalartAllmaras(m) = self {
            m.evaluate_programmed(mesh, fv, u_b, gas.rho_b);
            m.validate(mesh, fv, flow, gas);
        }
    }

    /// `ρ (ν_t + ν)` with the gas of now, in the cells and on the boundary faces.
    pub(crate) fn mu_eff(&self, gas: &Gas) -> WithBoundary {
        let nut = match self {
            Self::SpalartAllmaras(m) => return m.mu_eff(gas),
            Self::KOmegaSst(m) => m.model.nut(),
        };
        let cells = gas.rho.iter().zip(&nut.cells).zip(gas.mu);
        let faces = gas.rho_b.iter().zip(&nut.faces).zip(gas.mu_b);
        (
            cells.map(|((&r, &t), &mu)| r * t + mu).collect(),
            faces
                .map(|((r, t), mu)| Some((*r)? * (*t)? + (*mu)?))
                .collect(),
        )
    }

    pub(crate) fn alphat(&self) -> Option<&ModelField> {
        match self {
            Self::SpalartAllmaras(m) => m.alphat(),
            Self::KOmegaSst(m) => Some(&m.alphat),
        }
    }

    /// The field whose change tells whether the turbulence has settled: ν̃, or ν_t.
    pub(crate) fn monitored(&self) -> &ModelField {
        match self {
            Self::SpalartAllmaras(m) => m.nu_tilda(),
            Self::KOmegaSst(m) => m.model.nut(),
        }
    }

    /// Advances the model by the step the flow has just taken.
    pub(crate) fn correct(
        &mut self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        (u, u_bc): (&[Vec3], &VectorBoundary),
        phi: &[f64],
        (gas, sound_squared): (&Gas, &[f64]),
        log: &mut dyn FnMut(&str),
    ) -> Result<()> {
        match self {
            Self::SpalartAllmaras(m) => {
                m.correct(mesh, fv, (u, u_bc), phi, gas, log)?;
            }
            Self::KOmegaSst(m) => {
                m.model.set_medium(medium(gas));
                let step = LocalStep {
                    rho_old: gas.rho_old,
                    r_delta_t: gas.r_delta_t,
                    sound_squared,
                };
                m.model.correct(mesh, fv, u, u_bc, phi, Some(step), log)?;
                m.correct_alphat(mesh, gas.rho, gas.rho_b);
            }
        }
        Ok(())
    }

    pub(crate) fn write(&self, mesh: &PolyMesh, dir: &std::path::Path, time: &str) -> Result<()> {
        match self {
            Self::SpalartAllmaras(m) => m.write(mesh, dir, time),
            Self::KOmegaSst(m) => {
                m.model.write(mesh, dir, time)?;
                let mut out = m.alphat.to_write(mesh);
                out.drop_zero_gradient_values();
                out.write(dir, time)?;
                Ok(())
            }
        }
    }
}
