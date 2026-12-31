// SPDX-License-Identifier: MIT OR Apache-2.0
//! An airfoil in a stream near the speed of sound, where shocks stand on it: the C-grid of
//! [`Airfoil`] with air as a compressible gas, run to its steady state by the engine's
//! density-based solver (`vortiaCentralFoam`, local time steps, implicit). Inviscid, or
//! turbulent with Spalart–Allmaras or k-ω SST and an adiabatic wall.
//!
//! The stream is given as Fluent asks for it, by its Mach number, pressure and temperature, and
//! air's viscosity follows from the temperature; a Reynolds number, as wind tunnels give, sets
//! the pressure instead.

use crate::airfoil::{Airfoil, DEPTH, field_file, first_cell, inlet_out};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::size;

/// The gas constant of air, in J/(kg·K), its heat capacity at constant pressure and what the
/// solver divides by to get the first.
const GAS_CONSTANT: f64 = 287.05;
const HEAT_CAPACITY: f64 = 1004.675;
const MOLAR_GAS_CONSTANT: f64 = 8_314.462_618;
/// Sutherland's law for air: `μ = As √T / (1 + Ts/T)`, from 1.716e-5 Pa·s at 273.11 K and 110.56 K.
const SUTHERLAND: (f64, f64) = (1.458_67e-6, 110.56);
const PRANDTL: f64 = 0.71;

/// What the gas does at the wall and in the boundary layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GasModel {
    /// No viscosity: the shocks and the lift, without a boundary layer.
    Inviscid,
    SpalartAllmaras,
    KOmegaSst,
}

/// An airfoil in a compressible stream.
#[derive(Debug, Clone, PartialEq)]
pub struct TransonicAirfoil {
    /// The profile, the angle of attack and the grid. Its speed, Reynolds number, model and
    /// turbulence are not read: those below say them.
    pub foil: Airfoil,
    pub mach: f64,
    /// Static pressure of the stream, in Pa, when no Reynolds number is given.
    pub pressure: f64,
    /// Static temperature of the stream, in K.
    pub temperature: f64,
    /// The Reynolds number on the chord; the pressure is then the one that gives it.
    pub reynolds: Option<f64>,
    /// A constant viscosity, in Pa·s, in place of Sutherland's law.
    pub viscosity: Option<f64>,
    pub model: GasModel,
    /// Turbulence intensity of the stream (a fraction of its speed), for k-ω SST.
    pub intensity: f64,
    /// Turbulent over laminar viscosity in the stream.
    pub viscosity_ratio: f64,
    pub iterations: usize,
}

impl Default for TransonicAirfoil {
    /// The RAE 2822 at Mach 0.73, 2.79° and Reynolds 6.5·10⁶, case VMFL017 of Fluent's
    /// verification manual.
    fn default() -> Self {
        Self {
            foil: Airfoil {
                profile: crate::Profile::rae_2822().ok(),
                alpha: 2.79,
                far: 100.0,
                wake: 100.0,
                cells_chord: 120,
                cells_normal: 96,
                cells_wake: 48,
                yplus: 1.0,
                ..Airfoil::default()
            },
            mach: 0.73,
            pressure: 101_325.0,
            temperature: 300.0,
            reynolds: Some(6.5e6),
            viscosity: None,
            model: GasModel::KOmegaSst,
            intensity: 0.0005,
            viscosity_ratio: 10.0,
            iterations: 6000,
        }
    }
}

/// The stream a case has, whatever it was given by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreeStream {
    pub speed: f64,
    pub pressure: f64,
    pub density: f64,
    pub viscosity: f64,
    pub reynolds: f64,
}

/// The turbulent viscosity variable of Spalart–Allmaras, over the laminar viscosity, that gives
/// `ratio` times the laminar viscosity: `χ⁴ = ratio (χ³ + 7.1³)`, by Newton's method.
fn spalart_variable(ratio: f64) -> f64 {
    let c = 7.1_f64.powi(3);
    let mut x = ratio + 7.1;
    for _ in 0..60 {
        let f = x.powi(4) - ratio * (x.powi(3) + c);
        x -= f / (4.0 * x.powi(3) - 3.0 * ratio * x * x);
    }
    x
}

impl TransonicAirfoil {
    /// Sets one number by its name: those of an airfoil's shape and grid (`naca`, `alpha`,
    /// `chord`, `far`, `wake`, `cells-chord`, `cells-normal`, `cells-wake`, `yplus`), and `mach`,
    /// `pressure`, `temperature`, `reynolds`, `viscosity`, `model` (0 Spalart–Allmaras, 1 k-ω
    /// SST, 2 inviscid), `intensity`, `viscosity-ratio` and `iterations`.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match name {
            "mach" => self.mach = value,
            "pressure" => {
                self.pressure = value;
                self.reynolds = None;
            }
            "temperature" => self.temperature = value,
            "reynolds" => self.reynolds = Some(value),
            "viscosity" => self.viscosity = Some(value),
            "intensity" => self.intensity = value,
            "viscosity-ratio" => self.viscosity_ratio = value,
            "iterations" => self.iterations = crate::whole(name, value)?,
            "model" => {
                self.model = match value {
                    0.0 => GasModel::SpalartAllmaras,
                    1.0 => GasModel::KOmegaSst,
                    2.0 => GasModel::Inviscid,
                    _ => {
                        return Err(CaseError::Invalid(
                            "model is 0 (Spalart–Allmaras), 1 (k-ω SST) or 2 (inviscid)".into(),
                        ));
                    }
                }
            }
            "speed" => return Err(crate::unknown(name, "a compressible airfoil")),
            _ => {
                return self.foil.set(name, value).map_err(|e| match e {
                    CaseError::Invalid(m) if m.contains("an airfoil") => {
                        crate::unknown(name, "a compressible airfoil")
                    }
                    e => e,
                });
            }
        }
        Ok(())
    }

    /// The stream's speed, pressure, density, viscosity and Reynolds number.
    pub fn stream(&self) -> Result<FreeStream> {
        let chord = size("the chord", self.foil.chord, 1.0e4)?;
        let mach = size("the Mach number", self.mach, 5.0)?;
        let t = size("the stream's temperature", self.temperature, 5000.0)?;
        let gamma = HEAT_CAPACITY / (HEAT_CAPACITY - GAS_CONSTANT);
        let speed = mach * (gamma * GAS_CONSTANT * t).sqrt();
        let viscosity = match self.viscosity {
            Some(mu) => size("the viscosity", mu, 10.0)?,
            None => SUTHERLAND.0 * t.sqrt() / (1.0 + SUTHERLAND.1 / t),
        };
        let pressure = match self.reynolds.filter(|_| self.model != GasModel::Inviscid) {
            Some(re) => {
                let re = size("the Reynolds number", re, 1.0e10)?;
                re * viscosity / (speed * chord) * GAS_CONSTANT * t
            }
            None => self.pressure,
        };
        let pressure = size("the stream's pressure", pressure, 1.0e9)?;
        let density = pressure / (GAS_CONSTANT * t);
        Ok(FreeStream {
            speed,
            pressure,
            density,
            viscosity,
            reynolds: density * speed * chord / viscosity,
        })
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let foil = &self.foil;
        let stream = self.stream()?;
        let FreeStream {
            speed,
            pressure,
            density,
            viscosity,
            reynolds,
        } = stream;
        let t = self.temperature;
        let (sin_a, cos_a) = foil.angle()?.sin_cos();
        let chord = foil.chord;
        let yplus = size("the y+", foil.yplus, 1.0e4)?;
        let intensity = size("the turbulence intensity", self.intensity, 1.0)?;
        let ratio = size("the viscosity ratio", self.viscosity_ratio, 1.0e5)?;
        let end = crate::count("the iterations", self.iterations, 1, 1_000_000)?;
        let viscous = self.model != GasModel::Inviscid;
        let sst = self.model == GasModel::KOmegaSst;
        let y1 = if viscous {
            // The y+ is that of the cell's centre, which is where the wall functions take it.
            2.0 * first_cell(yplus, reynolds, chord)
        } else {
            // Nearly square cells on the surface, which has no boundary layer.
            0.32 * chord / foil.cells_chord.max(1) as f64
        };
        let block_mesh_dict = foil.c_grid(y1)?;

        let open = |name: &str, value: &str| {
            format!(
                "type            {name};\nfreestreamValue uniform {value};\nvalue           uniform {value};"
            )
        };
        let zero = "type            zeroGradient;";
        let calculated = "type            calculated;\nvalue           uniform 0;";
        let u = format!("({:?} {:?} 0)", speed * cos_a, speed * sin_a);
        let scalar = |name: &'static str,
                      path: &'static str,
                      dims: &str,
                      value: f64,
                      wall: &str,
                      far: &str| {
            field_file(
                "volScalarField",
                name,
                path,
                dims,
                &format!("uniform {value:?}"),
                [wall, far, far],
            )
        };
        let mut files = vec![
            File {
                path: "system/blockMeshDict",
                text: block_mesh_dict.clone(),
            },
            File {
                path: "constant/airfoilProperties",
                text: format!(
                    "{}profile         \"{}\";\nnaca            {};\nalpha           {};\nchord           {chord};\ndepth           {};\nspeed           {speed:?};\nreynolds        {:?};\nmach            {};\npressure        {pressure:?};\ntemperature     {t};\ndensity         {density:?};\ndragDir         ({cos_a} {sin_a} 0);\nliftDir         ({} {cos_a} 0);\npitchCentre     ({} 0 0);\n",
                    header("dictionary", "constant", "airfoilProperties"),
                    foil.label(),
                    foil.naca,
                    foil.alpha,
                    DEPTH * chord,
                    if viscous { reynolds } else { 0.0 },
                    self.mach,
                    -sin_a,
                    0.25 * chord,
                ),
            },
            field_file(
                "volVectorField",
                "U",
                "0/U",
                "[0 1 -1 0 0 0 0]",
                &format!("uniform {u}"),
                [
                    if viscous {
                        "type            noSlip;"
                    } else {
                        "type            slip;"
                    },
                    &open("freestreamVelocity", &u),
                    &open("freestreamVelocity", &u),
                ],
            ),
            scalar(
                "p",
                "0/p",
                "[1 -1 -2 0 0 0 0]",
                pressure,
                zero,
                &open("freestreamPressure", &format!("{pressure:?}")),
            ),
            scalar(
                "T",
                "0/T",
                "[0 0 0 1 0 0 0]",
                t,
                zero,
                &inlet_out(&format!("{t:?}")),
            ),
        ];
        // Drag, lift and moment every iteration, which also tell when the run may end.
        let forces = format!(
            "    {}\n    {{\n        type            forceCoeffs;\n        patches         (airfoil);\n        rho             rhoInf;\n        rhoInf          {density:?};\n        magUInf         {speed:?};\n        lRef            {chord};\n        Aref            {:?};\n        dragDir         ({cos_a} {sin_a} 0);\n        liftDir         ({} {cos_a} 0);\n        CofR            ({} 0 0);\n        writeControl    timeStep;\n        writeInterval   1;\n    }}\n",
            crate::FORCE_RECORD,
            DEPTH * chord * chord,
            -sin_a,
            0.25 * chord,
        );
        let nu = viscosity / density;
        if sst {
            let k = 1.5 * (speed * intensity).powi(2);
            let omega = k / (ratio * nu);
            for (name, path, dims, value, wall) in [
                ("k", "0/k", "[0 2 -2 0 0 0 0]", k, "kqRWallFunction"),
                (
                    "omega",
                    "0/omega",
                    "[0 0 -1 0 0 0 0]",
                    omega,
                    "omegaWallFunction",
                ),
            ] {
                let wall = format!("type            {wall};\nvalue           uniform {value:?};");
                files.push(scalar(
                    name,
                    path,
                    dims,
                    value,
                    &wall,
                    &inlet_out(&format!("{value:?}")),
                ));
            }
        } else if viscous {
            let value = spalart_variable(ratio) * nu;
            files.push(scalar(
                "nuTilda",
                "0/nuTilda",
                "[0 2 -1 0 0 0 0]",
                value,
                "type            fixedValue;\nvalue           uniform 0;",
                &inlet_out(&format!("{value:?}")),
            ));
        }
        if viscous {
            let wall = if sst {
                "nutkWallFunction"
            } else {
                "nutUSpaldingWallFunction"
            };
            files.push(scalar(
                "nut",
                "0/nut",
                "[0 2 -1 0 0 0 0]",
                0.0,
                &format!("type            {wall};\nvalue           uniform 0;"),
                calculated,
            ));
            files.push(scalar(
                "alphat",
                "0/alphat",
                "[1 -1 -1 0 0 0 0]",
                0.0,
                "type            compressible::alphatWallFunction;\nPrt             0.85;\nvalue           uniform 0;",
                calculated,
            ));
        }
        files.extend(self.settings(end, &forces));
        Ok(FileSet {
            files,
            block_mesh_dict,
            raw_mesh: None,
            solid_mesh: None,
            application: "vortiaCentralFoam",
        })
    }

    /// The gas, the turbulence model, the schemes and the run.
    fn settings(&self, end: usize, forces: &str) -> Vec<File> {
        let viscous = self.model != GasModel::Inviscid;
        let (law, transport) = match (viscous, self.viscosity) {
            (false, _) => (
                "const",
                format!("mu              0;\n        Pr              {PRANDTL};"),
            ),
            (true, Some(mu)) => (
                "const",
                format!("mu              {mu:?};\n        Pr              {PRANDTL};"),
            ),
            (true, None) => (
                "sutherland",
                format!(
                    "As              {:?};\n        Ts              {:?};",
                    SUTHERLAND.0, SUTHERLAND.1
                ),
            ),
        };
        // Around the nose a cell of the wall is far thinner than the arc it covers, so the way to
        // the next one along the wall climbs out of the boundary layer. The full gradient there
        // sent the limiter to the downwind cell, and the flow broke down at a first cell of y+ 30.
        let limited = if viscous {
            "    grad(rhoU)      cellLimited Gauss linear 1;\n"
        } else {
            ""
        };
        let (turbulence, convected) = match self.model {
            GasModel::Inviscid => ("simulationType  laminar;\n".to_owned(), ""),
            GasModel::SpalartAllmaras => (
                ras("SpalartAllmaras"),
                "    div(phi,nuTilda) bounded Gauss upwind;\n    div(((rho*nuEff)*dev2(T(grad(U))))) Gauss linear;\n",
            ),
            GasModel::KOmegaSst => (
                ras("kOmegaSST"),
                "    div(phi,k)      bounded Gauss upwind;\n    div(phi,omega)  bounded Gauss upwind;\n    div(((rho*nuEff)*dev2(T(grad(U))))) Gauss linear;\n",
            ),
        };
        let solved = match self.model {
            GasModel::Inviscid => "(U|e)",
            GasModel::SpalartAllmaras => "(U|e|nuTilda)",
            GasModel::KOmegaSst => "(U|e|k|omega)",
        };
        vec![
            File {
                path: "constant/thermophysicalProperties",
                text: format!(
                    "{}thermoType\n{{\n    type            hePsiThermo;\n    mixture         pureMixture;\n    transport       {law};\n    thermo          hConst;\n    equationOfState perfectGas;\n    specie          specie;\n    energy          sensibleInternalEnergy;\n}}\n\nmixture\n{{\n    specie\n    {{\n        molWeight       {:?};\n    }}\n    thermodynamics\n    {{\n        Cp              {HEAT_CAPACITY};\n        Hf              0;\n    }}\n    transport\n    {{\n        {transport}\n    }}\n}}\n",
                    header("dictionary", "constant", "thermophysicalProperties"),
                    MOLAR_GAS_CONSTANT / GAS_CONSTANT,
                ),
            },
            File {
                path: "constant/turbulenceProperties",
                text: format!(
                    "{}{turbulence}",
                    header("dictionary", "constant", "turbulenceProperties")
                ),
            },
            File {
                path: "system/fvSchemes",
                text: format!(
                    "{}fluxScheme      HLLC;\n\nddtSchemes\n{{\n    default         localEuler;\n}}\n\ngradSchemes\n{{\n    default         Gauss linear;\n    grad(nuTilda)   cellLimited Gauss linear 1;\n{limited}}}\n\ndivSchemes\n{{\n    default         none;\n    div(tauMC)      Gauss linear;\n{convected}}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear limited 0.5;\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n    reconstruct(rho) vanLeer;\n    reconstruct(U)  vanLeerV;\n    reconstruct(T)  vanLeer;\n}}\n\nsnGradSchemes\n{{\n    default         limited 0.5;\n}}\n{}",
                    header("dictionary", "system", "fvSchemes"),
                    if viscous {
                        "\nwallDist\n{\n    method          meshWave;\n}\n"
                    } else {
                        ""
                    }
                ),
            },
            File {
                path: "system/fvSolution",
                text: format!(
                    "{}solvers\n{{\n    \"(rho|rhoU|rhoE)\"\n    {{\n        solver          diagonal;\n    }}\n    \"{solved}\"\n    {{\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-9;\n        relTol          0;\n    }}\n}}\n",
                    header("dictionary", "system", "fvSolution")
                ),
            },
            File {
                path: "system/controlDict",
                text: format!(
                    "{}application     vortiaCentralFoam;\nstartFrom       startTime;\nstartTime       0;\nstopAt          endTime;\nendTime         {end};\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   {end};\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  9;\nwriteCompression off;\ntimeFormat      general;\ntimePrecision   9;\nmaxCo           100;\nmaxDiffusionCo  100;\nimplicit        yes;\nimplicitSweeps  6;\nfreezeLimiters  {};\nmaxDeltaT       1;\nrDeltaTSmoothingCoeff 0.5;\n\nvortiaConvergence\n{{\n    forcesChange     0.001;\n    forcesIterations 500;\n}}\n\nfunctions\n{{\n{forces}}}\n",
                    header("dictionary", "system", "controlDict"),
                    1000.min(end),
                ),
            },
        ]
    }
}

fn ras(model: &str) -> String {
    format!(
        "simulationType  RAS;\n\nRAS\n{{\n    RASModel        {model};\n    turbulence      on;\n    printCoeffs     on;\n}}\n"
    )
}
